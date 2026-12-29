<script setup>
import { computed, ref } from "vue";
import { useLoad, busy } from "../lib/store.js";
import { act, get, post, upload } from "../lib/api.js";
import { ask } from "../lib/ask.js";
const { data, load } = useLoad("updates", 20);
const token = ref(""), found = ref(null), sending = ref(null), job = computed(() => busy("update"));
async function file(f) { if (!f) return; sending.value = 0; await act(async () => { await get("confirm"); return upload("POST", "updates/upload", f, (s) => (sending.value = s)); }); sending.value = null; }
async function saveToken(t) { if (await act(() => post("updates/token", { token: t }), "Saved")) { token.value = ""; load(); } }
const check = async () => (found.value = (await act(() => post("updates/check"))) || null);
async function back() { if (await ask({ title: "Go back to the other version?", text: "The server restarts into the version in the other slot. Your data stays.", ok: "Go back" })) { if (await act(() => post("updates/rollback"))) act(() => post("power/reboot"), "Restarting"); } }
async function restart() { if (await ask({ title: "Restart now?", text: "Apps stop for a minute or two.", ok: "Restart" })) act(() => post("power/reboot"), "Restarting"); }
</script>
<template>
  <div class="page"><h1>Updates</h1>
    <Panel title="NuvoraOS"><dl class="facts"><dt>Version</dt><dd>{{ data?.version }}</dd><dt>Build</dt><dd class="mono">{{ data?.commit }}</dd><dt>Running from slot</dt><dd>{{ data?.slot || "not started from a slot" }}</dd><dt>Last known good slot</dt><dd>{{ data?.slots?.good || "unknown" }}</dd></dl>
      <p v-if="data?.failed_slot" class="note">The last update did not start properly, so the server went back to the version before it by itself.</p>
      <div class="row" style="margin-top: 1rem"><button v-if="data?.waiting" class="btn primary" @click="restart">Restart to finish the update</button><button class="btn" :disabled="!data?.other_available" @click="back">Go back to the other version</button></div></Panel>
    <Panel title="Install an update" note="The new version goes to the unused slot. If it does not start properly, the server returns to this one. Your data is not touched.">
      <Meter v-if="job || sending != null" :label="sending != null ? 'Uploading' : job.title" :value="sending != null ? sending * 100 : (job.percent ?? undefined)" :warn="101" :text="sending != null ? Math.round(sending * 100) + '%' : job.percent == null ? 'working' : job.percent + '%'" :sub="job?.message" />
      <template v-else><p>New versions come from the releases of this repository: <a class="mono" translate="no" :href="`https://github.com/${data?.repo}/releases`" target="_blank" rel="noopener">{{ data?.repo }}</a></p>
        <div class="row" style="margin-top: 0.8rem"><button class="btn primary" @click="check">Look for a new version</button><template v-if="found"><span>{{ found.newer ? `Version ${found.version} is available.` : "This is the newest version." }}</span><button v-if="found.newer" class="btn primary" @click="act(() => post('updates/install'))">Install it</button></template></div>
        <pre v-if="found?.newer && found.notes" class="small" translate="no" style="white-space: pre-wrap; margin-top: 0.8rem">{{ found.notes }}</pre>
        <label class="field" style="margin-top: 1.2rem"><span>Or an update file (.update) downloaded from there</span><input type="file" accept=".update" @change="file($event.target.files[0])" /></label>
        <form class="row" style="margin-top: 1.2rem" @submit.prevent="saveToken(token)"><label class="field grow"><span>Access token, only for a private repository</span><input v-model="token" type="password" autocomplete="off" :placeholder="data?.token ? 'saved; type to replace' : 'not set'" /></label><button class="btn" style="align-self: end" :disabled="!token">Save</button><button v-if="data?.token" type="button" class="btn" style="align-self: end" @click="saveToken('')">Remove</button></form>
        <p class="small dim">Make one on GitHub under Settings, Developer settings, Fine-grained tokens. Choose only this repository and allow it to read Contents, nothing else.</p></template></Panel>
    <p class="small dim">Applications update separately, on their own pages.</p></div>
</template>
