<script setup>
// Puts the system from the USB stick on a drive of this machine.
import { computed, reactive, ref } from "vue";
import { busy, useLoad } from "../lib/store.js";
import { act, post } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { bytes } from "../lib/format.js";
const { data } = useLoad("storage/install", 20);
const chosen = ref(null), f = reactive({ all: true, mb: 0 });
const job = computed(() => busy("install"));
const done = ref(null);
function choose(d) { chosen.value = d; f.all = true; f.mb = Math.min(d.data_max_mb, Math.max(data.value.data_min_mb, Math.floor(d.data_max_mb / 2))); }
async function install() {
  const d = chosen.value, word = `erase ${d.name}`;
  const typed = await ask({ title: `Erase ${d.name} and install?`, text: `Everything on ${d.model || d.name} (${bytes(d.size)}) will be destroyed, also another system such as Windows. This cannot be undone.`, word, ok: "Erase and install" });
  if (typed !== word) return;
  chosen.value = null;
  const r = await act(() => post("storage/install", { device: d.name, confirm: word, seen: d.size, data_mb: f.all ? 0 : f.mb }));
  if (r) done.value = d;
}
</script>
<template>
  <Panel v-if="data?.possible" title="Install on this machine" note="NuvoraOS runs from the USB stick now. On a drive of this machine it is much faster and has more room. Your account, settings and files come along.">
    <Meter v-if="job" label="Installing" :value="job.percent ?? undefined" :warn="101" text="" :sub="job.message" />
    <p v-else-if="data.apps.length" class="note">Apps cannot be taken along. Save what you need with Backups, remove them here, and install them again on the new drive: <span translate="no">{{ data.apps.join(", ") }}</span></p>
    <p v-else-if="!data.drives.length" class="empty">No other drive was found in this machine. If there is one, look in its firmware settings: the storage mode has to be AHCI, not RAID.</p>
    <template v-else><p v-if="done" class="note">When the installation is done, shut down, take the USB stick out, and switch the machine on again.</p>
      <ul class="list"><li v-for="d in data.drives" :key="d.name"><div class="grow" style="min-width: 12rem"><strong translate="no">{{ d.model || d.name }}</strong> <span class="dim small"><span translate="no">{{ d.name }}</span> · {{ bytes(d.size) }}</span><div v-if="d.reason" class="small dim">{{ d.reason }}</div><div v-else-if="d.holds.length" class="small dim">On it now: <span translate="no">{{ d.holds.join(", ") }}</span></div></div><button class="btn primary" :disabled="!!d.reason" @click="choose(d)">Install here</button></li></ul></template>
    <Modal v-if="chosen" :title="`Install on ${chosen.name}`" @close="chosen = null"><form class="stack" @submit.prevent="install">
      <p class="dim">The whole drive is erased. The system itself always takes about 7 GB.</p>
      <label class="check"><input v-model="f.all" type="checkbox" /> Use everything else for apps and files</label>
      <Limit v-if="!f.all" v-model="f.mb" label="Space for apps and files" unit="MB" :min="data.data_min_mb" :max="chosen.data_max_mb" :step="1024" note="The rest stays free, for a partition of its own." />
      <button class="btn danger">Continue</button></form></Modal>
  </Panel>
</template>
