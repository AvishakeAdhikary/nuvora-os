<script setup>
import { reactive } from "vue";
import { useLoad } from "../lib/store.js";
import { act, del, post } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { bytes, pct, span, enc } from "../lib/format.js";
const { data, load } = useLoad("cluster", 15), f = reactive({ name: "", url: "http://", token: "" });
async function add() { if (await act(() => post("cluster", { ...f }), "Server added")) Object.assign(f, { name: "", url: "http://", token: "" }); load(); }
async function drop(n) { if (await ask({ title: `Remove ${n.name}?`, text: "The other server itself is not changed.", ok: "Remove" })) { await act(() => del("cluster/" + enc(n.name))); load(); } }
</script>
<template>
  <div class="page"><h1>Cluster</h1><p class="dim">Watch your other NuvoraOS servers from here. Each one is managed on its own dashboard.</p>
    <div class="grid"><Panel v-for="n in data" :key="n.name" :title="n.name" :note="n.url"><p v-if="n.status.error" class="note">{{ n.status.error }}</p><div v-else class="stack"><Meter label="Processor" :value="n.status.point?.cpu" :text="pct(n.status.point?.cpu)" /><Meter label="Memory" :value="n.status.point?.memory" :text="pct(n.status.point?.memory)" /><p class="small dim">Version {{ n.status.version }} · up {{ span(n.status.uptime) }} · {{ bytes(n.status.space?.data?.available) }} free</p></div><div class="row" style="margin-top: 1rem"><a class="btn" :href="n.url" target="_blank" rel="noopener">Open</a><button class="btn danger end" @click="drop(n)">Remove</button></div></Panel></div><p v-if="data && !data.length" class="empty">No other servers yet.</p>
    <Panel title="Add a server" note="On the other server, make a token of type “read” on the Security page."><form class="grid" style="align-items: end" @submit.prevent="add"><label class="field"><span>Name</span><input v-model="f.name" required /></label><label class="field"><span>Address</span><input v-model="f.url" class="mono" type="url" required /></label><label class="field"><span>Token</span><input v-model="f.token" type="password" required autocomplete="off" /></label><button class="btn primary">Add</button></form></Panel></div>
</template>
