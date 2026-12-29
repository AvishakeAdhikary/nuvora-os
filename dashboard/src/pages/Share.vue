<script setup>
import { onUnmounted, ref, shallowRef } from "vue";
import { act, post } from "../lib/api.js";
import { room } from "../lib/rtc.js";
import Transfer from "../ui/Transfer.vue";
const s = shallowRef(null), link = ref("");
// Guests have no certificate of this server. Inside the house, the page for them also works without.
const guests = /\.local$|^\d+\.\d+\.\d+\.\d+$/.test(location.hostname) ? `http://${location.hostname}` : location.origin;
async function start() { const r = await act(() => post("share")); if (r) { s.value?.close(); link.value = `${guests}/join/${r.code}`; s.value = room(r.code, true); } }
onUnmounted(() => s.value?.close());
const copy = () => act(() => navigator.clipboard.writeText(link.value), "Copied");
</script>
<template>
  <div class="page"><h1>Direct share</h1><p class="dim">Send files straight from this browser to another one on your network. They do not pass through the server or stay on it. The other person needs no account.</p>
    <Panel class="stack"><button v-if="!s || s.state === 'closed'" class="btn primary" @click="start">Start a share</button><template v-if="s && s.state === 'waiting'"><p>Open this address in the other browser within 15 minutes:</p><div class="row"><code class="out grow break">{{ link }}</code><button class="btn" @click="copy">Copy</button></div><p class="dim small" role="status">Waiting for the other browser…</p></template><Transfer v-if="s" :s="s" /></Panel></div>
</template>
<style scoped>.panel { display: grid; gap: 1rem; justify-items: start; } .panel > * { max-width: 100%; }</style>
