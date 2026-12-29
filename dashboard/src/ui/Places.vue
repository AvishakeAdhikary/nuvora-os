<script setup>
// Where each AI job runs: here, on another NuvoraOS, at a provider, or on a speech server.
import { reactive, watch } from "vue";
import { useLoad } from "../lib/store.js";
import { act, post, put } from "../lib/api.js";
import { when } from "../lib/format.js";
const { data: d, load } = useLoad("ai/places", 20);
const names = { engine: "Speech recognition: English, Chinese, Japanese, Korean, Cantonese", engine_indic: "Speech recognition: Hindi and Bengali", engine_voice: "Voices", engine_wake: "Your own wake words", vision: "Object detection" };
const sent = { engine: "Recordings of what you say after the wake word", engine_indic: "Recordings of what you say after the wake word", engine_voice: "The text of every spoken answer", engine_wake: "Everything the microphone hears, all the time", vision: "Pictures of your cameras, and pictures you try here" };
const kinds = { "": "This server", server: "Another NuvoraOS", provider: "Provider", wyoming: "Speech server (Wyoming)" };
const f = reactive({}), tried = reactive({}), busy = reactive({});
watch(d, (v) => { for (const j of v?.jobs || []) f[j.job] ||= { ...j.place }; });
const options = (j) => (f[j.job].kind === "server" ? d.value.servers : d.value.providers.filter((p) => j.job === "vision" || p.api === "openai").map((p) => p.name));
const same = (j) => ["kind", "to", "model", "voice", "fallback"].every((k) => f[j.job][k] === j.place[k]);
const pick = (j) => { const p = f[j.job]; Object.assign(p, { to: p.kind === "server" || p.kind === "provider" ? options(j)[0] || "" : "", model: "", voice: "", fallback: j.here }); };
async function save(j) { busy[j.job] = true; if (await act(() => put("ai/places", { job: j.job, place: f[j.job] }), "Saved")) { delete tried[j.job]; await load(); } busy[j.job] = false; }
async function test(j) { busy[j.job] = true; tried[j.job] = await act(() => post("ai/places/test", { job: j.job })) || null; await load(); busy[j.job] = false; }
</script>
<template>
  <Panel title="Where it runs" note="A job that runs elsewhere frees the memory of its model here. The keys stay on this server.">
    <ul v-if="d" class="list"><li v-for="j in d.jobs" :key="j.job" class="job">
      <div class="grow"><strong>{{ names[j.job] }}</strong><p class="small dim">{{ sent[j.job] }}</p></div>
      <span v-if="!j.place.kind" class="pill">{{ j.here ? "on this server" : "not installed" }}</span><span v-else-if="j.missing" class="pill bad">not in the list any more</span><span v-else-if="j.last" class="pill" :class="j.last.ok ? 'good' : 'warn'">{{ j.last.ok ? "works" : "failed" }}</span><span v-else class="pill">not used yet</span>
      <form v-if="f[j.job]" class="full stack" @submit.prevent="save(j)">
        <div class="grid" style="--min: 12rem">
          <label class="field"><span>Place</span><select v-model="f[j.job].kind" @change="pick(j)"><option value="">{{ kinds[""] }}</option><option v-for="k in j.kinds" :key="k" :value="k">{{ kinds[k] }}</option></select></label>
          <label v-if="['server', 'provider'].includes(f[j.job].kind)" class="field"><span>Name</span><select v-model="f[j.job].to" required><option v-for="n in options(j)" :key="n" :value="n" translate="no">{{ n }}</option></select><small v-if="!options(j).length">{{ f[j.job].kind === "server" ? "Add the server on the page Cluster first." : "Add one on the tab Providers first." }}</small></label>
          <label v-if="f[j.job].kind === 'wyoming'" class="field"><span>Address and port</span><input v-model="f[j.job].to" class="mono" required placeholder="192.168.1.20:10300" /></label>
          <label v-if="f[j.job].kind === 'provider' || f[j.job].kind === 'wyoming'" class="field"><span>Model</span><input v-model="f[j.job].model" class="mono" :placeholder="f[j.job].kind === 'provider' ? { engine_voice: 'tts-1', vision: '' }[j.job] ?? 'whisper-1' : ''" /></label>
          <label v-if="j.job === 'engine_voice' && f[j.job].kind" class="field"><span>Voice</span><input v-model="f[j.job].voice" class="mono" :placeholder="f[j.job].kind === 'provider' ? 'alloy' : ''" /></label></div>
        <label v-if="f[j.job].kind" class="check"><input v-model="f[j.job].fallback" type="checkbox" /> This server takes over when it fails</label>
        <p v-if="f[j.job].kind && f[j.job].fallback && !j.here" class="note">The app for this job is not installed here, so nothing can take over.</p>
        <p v-if="j.place.kind && j.home === false" class="note">This leaves your house. The provider decides what happens to it.</p>
        <p v-if="j.job === 'vision' && f[j.job].kind === 'provider'" class="note">A provider only says what is in a picture, not where. Each watched camera sends a picture every 32 seconds, day and night, and the provider may charge for each.</p>
        <p v-if="j.last && !j.last.ok" class="note bad"><span translate="no">{{ j.last.why }}</span></p>
        <div class="row"><button v-if="!same(j)" class="btn primary" :disabled="busy[j.job]">Save</button><button v-if="j.place.kind && same(j)" type="button" class="btn" :disabled="busy[j.job]" @click="test(j)">{{ busy[j.job] ? "Testing…" : "Test" }}</button>
          <span v-if="tried[j.job]" class="small dim" role="status">{{ tried[j.job].heard != null ? "It understood:" : "It answered." }} <q v-if="tried[j.job].heard != null" translate="no">{{ tried[j.job].heard }}</q> <span class="num">{{ tried[j.job].ms }} ms</span></span>
          <span v-else-if="j.last" class="small dim">{{ when(j.last.at) }}</span></div></form></li></ul>
    <p class="small dim" style="margin-top: 1rem">Elsewhere too: the <RouterLink to="/ai?tab=Agent">language model</RouterLink> and the web search on the tab Agent, and photo recognition in the settings of <RouterLink to="/apps/immich">Immich</RouterLink>.</p></Panel>
</template>
<style scoped>.job > .grow { min-width: min(100%, 18rem); } .full { flex-basis: 100%; gap: 0.8rem; }</style>
