<script setup>
import { useLoad } from "../lib/store.js";
import { act, del, post } from "../lib/api.js";
import { when } from "../lib/format.js";
import { ask } from "../lib/ask.js";
const { data, load } = useLoad("inbox", 20);
async function clear() { if (await ask({ title: "Empty the inbox?", ok: "Empty it" })) { await act(() => del("inbox")); load(); } }
</script>
<template>
  <div class="page"><div class="row"><h1 class="grow">Inbox</h1><button class="btn" :disabled="!data?.length" @click="act(() => post('inbox')).then(load)">Mark as read</button><button class="btn danger" :disabled="!data?.length" @click="clear">Empty</button></div>
    <Panel><p v-if="data && !data.length" class="empty">Nothing here. Warnings, finished updates and routines arrive in this list.</p><ul class="list"><li v-for="m in data" :key="m.id"><div class="grow"><div class="row"><strong class="grow">{{ m.title }}</strong><span v-if="!m.read" class="pill warn">new</span><span class="small dim">{{ when(m.time) }}</span></div><p v-if="m.kind === 'restart'" class="dim body">{{ m.body }}</p><pre v-else-if="m.body" class="dim body">{{ m.body }}</pre></div></li></ul></Panel><p class="small dim">To get these on your phone, set up notifications in <RouterLink to="/settings">Settings</RouterLink>.</p></div>
</template>
<style scoped>.body { font-family: var(--sans); font-size: 0.9rem; margin-top: 0.3rem; }</style>
