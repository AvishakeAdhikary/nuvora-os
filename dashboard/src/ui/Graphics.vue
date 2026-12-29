<script setup>
// The graphics cards of a PC, and NVIDIA's driver.
import { computed, ref } from "vue";
import { busy, useLoad } from "../lib/store.js";
import { act, put } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { pct } from "../lib/format.js";
const { data: d, load } = useLoad("graphics", 6);
const job = computed(() => busy("graphics")), agree = ref(false), n = computed(() => d.value?.nvidia);
async function on() { await act(() => put("graphics", { on: true, accept: agree.value })); agree.value = false; load(); }
async function off() { if (await ask({ title: "Remove the NVIDIA driver?", text: "Language models and video conversion go on with the processor. The files from NVIDIA are deleted.", ok: "Remove" })) { await act(() => put("graphics", { on: false })); load(); } }
</script>
<template>
  <Panel title="Graphics cards"><p v-if="d && !d.cards.length" class="empty">No graphics card was found.</p>
    <ul class="list"><li v-for="c in d?.cards" :key="c.slot"><div class="grow" style="min-width: 12rem"><strong translate="no">{{ c.name }}</strong><p class="small dim"><span translate="no">{{ c.maker }}</span><template v-if="c.driver"> · Driver: <span translate="no">{{ c.driver }}</span></template><template v-if="c.celsius != null"> · <span class="num">{{ Math.round(c.celsius) }} °C</span></template></p></div>
      <div v-if="c.memory_mb" class="meters"><Meter label="Graphics memory" :value="c.used_mb != null ? (c.used_mb / c.memory_mb) * 100 : undefined" :text="`${c.used_mb ?? '?'} / ${c.memory_mb} MB`" /><Meter label="Load" :value="c.load ?? undefined" :text="pct(c.load)" /></div></li></ul></Panel>
  <Panel v-if="n" title="NVIDIA driver" note="Language models and video conversion can use the card. The limit for graphics memory is on the page of each app, under Limits.">
    <Meter v-if="job" label="Setting up" :value="job.percent ?? undefined" :warn="101" text="" :sub="job.message" />
    <template v-else><p v-if="n.why" class="note bad">{{ n.why }}</p>
      <div v-if="n.on" class="row"><span class="pill" :class="n.ready ? 'good' : 'warn'">{{ n.ready ? "ready" : "not running" }}</span><span class="mono dim" translate="no">{{ n.version }}</span><button class="btn end" @click="off">Remove</button></div>
      <form v-else class="stack" @submit.prevent="on"><p v-if="n.secure_boot" class="note">Secure Boot is on, so the kernel only starts drivers signed by Debian. Switch Secure Boot off in the firmware settings of this machine to use the NVIDIA driver.</p>
        <p class="dim">About 550 MB are downloaded from NVIDIA. These parts are not open source and have a licence of their own.</p>
        <p><a href="https://www.nvidia.com/en-us/drivers/nvidia-license/linux/" target="_blank" rel="noreferrer">Read NVIDIA's licence</a></p>
        <label class="check"><input v-model="agree" type="checkbox" required /> I accept NVIDIA's licence</label><button class="btn primary end" :disabled="n.secure_boot">Download and switch on</button></form></template></Panel>
</template>
<style scoped>.meters { display: grid; grid-template-columns: repeat(2, minmax(8rem, 1fr)); gap: 1rem; flex: 1 1 18rem; }</style>
