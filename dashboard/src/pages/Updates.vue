<script setup>
import { computed, ref, watch } from "vue";
import { useLoad, busy } from "../lib/store.js";
import { act, post, upload } from "../lib/api.js";
import { ask } from "../lib/ask.js";
const { data, load } = useLoad("updates", 20);
const url = ref(""), found = ref(null), sending = ref(null), job = computed(() => busy("update"));
let filled = false;
watch(data, (d) => { if (d && !filled) { filled = true; url.value = d.update_url || ""; } });
async function file(f) { if (!f) return; sending.value = 0; await act(() => upload("POST", "updates/upload", f, (s) => (sending.value = s))); sending.value = null; }
const check = async () => (found.value = (await act(() => post("updates/check"))) || null);
async function back() { if (await ask({ title: "Go back to the other version?", text: "The server restarts into the version in the other slot. Your data stays.", ok: "Go back" })) { if (await act(() => post("updates/rollback"))) act(() => post("power/reboot"), "Restarting"); } }
async function restart() { if (await ask({ title: "Restart now?", text: "Apps stop for a minute or two.", ok: "Restart" })) act(() => post("power/reboot"), "Restarting"); }
</script>
<template>
  <div class="page"><h1>Updates</h1>
    <Panel title="NuvoraOS"><dl class="facts"><dt>Version</dt><dd>{{ data?.version }}</dd><dt>Build</dt><dd class="mono">{{ data?.commit }}</dd><dt>Running from slot</dt><dd>{{ data?.slot || "not started from a slot" }}</dd><dt>Last known good slot</dt><dd>{{ data?.slots?.good || "unknown" }}</dd></dl>
      <p v-if="data?.failed_slot" class="note">The last update did not start properly, so the server went back to the version before it by itself.</p>
      <div class="row" style="margin-top: 1rem"><button v-if="data?.waiting" class="btn primary" @click="restart">Restart to finish the update</button><button class="btn" :disabled="!data?.other_available" @click="back">Go back to the other version</button></div></Panel>
    <Panel title="Install an update" note="The new version goes to the unused slot. If it does not start properly, the server returns to this one. Your data is not touched. Only files signed by the maker of this image are accepted.">
      <Meter v-if="job || sending != null" :label="sending != null ? 'Uploading' : job.title" :value="sending != null ? sending * 100 : (job.percent ?? undefined)" :warn="101" :text="sending != null ? Math.round(sending * 100) + '%' : job.percent == null ? 'working' : job.percent + '%'" :sub="job?.message" />
      <template v-else><label class="field"><span>Update file (.update)</span><input type="file" accept=".update" @change="file($event.target.files[0])" /></label>
        <form class="row" style="margin-top: 1.2rem" @submit.prevent="act(() => post('settings', { update_url: url }), 'Saved')"><label class="field grow"><span>Or an address that publishes updates (https)</span><input v-model="url" class="mono" type="url" placeholder="not set" /></label><button class="btn" style="align-self: end">Save</button><button type="button" class="btn" style="align-self: end" :disabled="!url" @click="check">Check</button></form>
        <div v-if="found" class="row" style="margin-top: 0.8rem"><span>{{ found.newer ? `Version ${found.version} is available.` : "This is the newest version." }}</span><button v-if="found.newer" class="btn primary" @click="act(() => post('updates/install'))">Install it</button></div></template></Panel>
    <p class="small dim">Applications update separately, on their own pages.</p></div>
</template>
