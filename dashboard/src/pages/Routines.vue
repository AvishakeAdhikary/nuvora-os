<script setup>
import { ref } from "vue";
import { useLoad, busy, state } from "../lib/store.js";
import { act, del, get, post, put } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { days } from "../lib/format.js";
const { data, load } = useLoad("routines"), { data: ai } = useLoad("ai");
const f = ref(null);
const edit = (r) => (f.value = { ...(r || { id: 0, name: "", enabled: true, at: "07:00", days: [], health: true, mail: false, speak: false, prompt: "Summarise this in a few short sentences.", provider: "" }), feedText: (r?.feeds || []).join("\n") });
async function save() { const { feedText, ...r } = f.value; if (await act(() => post("routines", { ...r, feeds: feedText.split("\n").map((x) => x.trim()).filter(Boolean) }), "Saved")) f.value = null; load(); }
async function drop(r) { if (await ask({ title: `Delete ${r.name}?`, ok: "Delete" })) { await act(() => del("routines/" + r.id)); load(); } }
const m = ref(null);
async function openMail() { const a = await act(() => get("mail-account")); if (a) m.value = { ...a, port: a.port || 993, password: "" }; }
async function saveMail() { if (await act(() => put("mail-account", { host: m.value.host, port: m.value.port, user: m.value.user, password: m.value.password }), m.value.host ? "The mailbox answers" : "Mailbox removed")) m.value = null; }
const flip = (d) => (f.value.days = f.value.days.includes(d) ? f.value.days.filter((x) => x !== d) : [...f.value.days, d].sort());
</script>
<template>
  <div class="page"><div class="row"><h1 class="grow">Routines</h1><button class="btn" @click="openMail">Mailbox</button><button class="btn primary" @click="edit()">New routine</button></div>
    <p class="dim">A routine collects news feeds, unread mail and the server's condition at a set time, can have a model summarise them, and puts the result in your <RouterLink to="/inbox">inbox</RouterLink>.</p>
    <Panel><p v-if="data && !data.length" class="empty">No routines yet.</p><ul class="list"><li v-for="r in data" :key="r.id"><div class="grow" style="min-width: 55%"><strong>{{ r.name }}</strong><p class="small dim">{{ r.at }}, {{ r.days.length ? r.days.map((d) => days[d]).join(", ") : "every day" }}{{ r.enabled ? "" : " · off" }}</p></div><button class="btn" :disabled="state.jobs.some((j) => j.state === 'running' && j.title.includes(r.name))" @click="act(() => post(`routines/${r.id}/run`))">Run now</button><button class="btn" @click="edit(r)">Edit</button><button class="btn danger" @click="drop(r)">Delete</button></li></ul></Panel>
    <Modal v-if="f" :title="f.id ? 'Edit routine' : 'New routine'" @close="f = null"><form class="stack" @submit.prevent="save"><div class="grid" style="--min: 11rem"><label class="field"><span>Name</span><input v-model="f.name" required /></label><label class="field"><span>Time</span><input v-model="f.at" type="time" required /></label></div>
      <fieldset class="row"><legend class="dim small">Days (none means every day)</legend><button v-for="(d, i) in days" :key="d" type="button" class="btn" :class="{ primary: f.days.includes(i) }" :aria-pressed="f.days.includes(i)" @click="flip(i)">{{ d }}</button></fieldset>
      <label class="field"><span>News feeds, one address per line</span><textarea v-model="f.feedText" class="mono" /></label><label class="check"><input v-model="f.health" type="checkbox" /> Include the server's condition</label>
      <label class="check"><input v-model="f.mail" type="checkbox" /> Include sender and subject of unread mail</label><label class="check"><input v-model="f.speak" type="checkbox" /> Read it aloud (needs Home Assistant and Voice assistant)</label>
      <label class="field"><span>Summarise with</span><select v-model="f.provider"><option value="">Nothing: send the text as it is</option><option value="local">Local AI on this server</option><option v-for="p in ai?.providers" :key="p.name">{{ p.name }}</option></select></label><label v-if="f.provider" class="field"><span>Instruction</span><textarea v-model="f.prompt" /></label>
      <label class="check"><input v-model="f.enabled" type="checkbox" /> On</label><button class="btn primary">Save</button></form></Modal>
    <Modal v-if="m" title="Mailbox" @close="m = null"><form class="stack" @submit.prevent="saveMail"><p class="small dim">Routines read sender and subject of unread mail over IMAP. Nothing in the mailbox is changed. Many providers want an app password here. If a routine uses an online model, it receives these lines.</p><div class="grid" style="--min: 9rem"><label class="field"><span>IMAP server</span><input v-model="m.host" class="mono" placeholder="imap.example.com" /></label><label class="field"><span>Port</span><input v-model.number="m.port" type="number" min="1" max="65535" required /></label></div>
      <label class="field"><span>User name</span><input v-model="m.user" autocomplete="off" /></label><label class="field"><span>Password</span><input v-model="m.password" type="password" autocomplete="new-password" :placeholder="m.password_set ? 'saved; type to replace' : ''" /></label><p class="small dim">Leave the server empty to remove the mailbox.</p><button class="btn primary">Check and save</button></form></Modal>
  </div>
</template>
<style scoped>fieldset { border: 0; padding: 0; margin: 0; }</style>
