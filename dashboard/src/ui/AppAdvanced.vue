<script setup>
// Limits, extra variables and configuration files of one app.
import { ref } from "vue";
import { act, get, put } from "../lib/api.js";
import { enc } from "../lib/format.js";
const p = defineProps({ id: String });
const max = ref({}), list = ref(null), files = ref(null), open = ref(null);
const text = (t, hidden) => Object.entries(t.env || {}).map(([k, v]) => `${k}=${hidden?.includes(k) ? "" : v}`).join("\n");
async function load() { const v = await act(() => get(`apps/${p.id}/advanced`)); if (v) max.value = v.max; if (v) list.value = v.services.map((s) => ({ ...s, t: { ...s.tweak }, env: text(s.tweak, s.hidden) })); files.value = await get(`apps/${p.id}/files`).catch(() => []); }
load();
const clean = (t) => ({ ...t, memory_mb: +t.memory_mb || 0, swap_mb: t.no_swap ? 0 : +t.swap_mb || 0, gpu_mb: +t.gpu_mb || 0, cpu_percent: +t.cpu_percent || 0, cpu_weight: +t.cpu_weight || 0, io_weight: +t.io_weight || 0, nice: +t.nice || 0 });
async function save(s) {
  const env = Object.fromEntries(s.env.split("\n").map((l) => l.trim()).filter((l) => l.includes("=")).map((l) => [l.slice(0, l.indexOf("=")).trim(), l.slice(l.indexOf("=") + 1)]));
  if (await act(() => put(`apps/${p.id}/advanced`, { service: s.name, tweak: { ...clean(s.t), env } }), "Saved")) load();
}
async function show(path) { const v = await act(() => get(`apps/${p.id}/file?path=${enc(path)}`)); if (v) open.value = { path, ...v }; }
async function write() { const o = open.value; if (await act(() => put(`apps/${p.id}/file`, { path: o.path, text: o.text, mark: o.mark }), "Saved. Restart the app to use it.")) open.value = null; }
</script>
<template>
  <Panel v-for="s in list" :key="s.name" :title="list.length > 1 ? `Limits: ${s.name}` : 'Limits'" note="An empty field or 0 keeps what the app comes with. Saving restarts the app."><form class="stack" @submit.prevent="save(s)"><div class="grid" style="--min: 13rem">
      <Limit v-model="s.t.memory_mb" label="Memory limit" unit="MB" :min="32" :max="max.memory_mb" :step="16" :zero="s.memory_mb ? `Comes with ${s.memory_mb} MB.` : 'No limit of its own.'" :note="`This machine has ${max.memory_mb} MB.`" />
      <Limit v-model="s.t.cpu_percent" label="Processor limit" unit="%" :min="5" :max="max.cpu_percent" :step="5" zero="No limit of its own." note="100 is one full core." />
      <Limit v-if="s.gpu && max.gpu_mb" v-model="s.t.gpu_mb" label="Graphics memory limit" unit="MB" :min="256" :max="max.gpu_mb" :step="128" zero="No limit of its own." note="A model that does not fit goes on in normal memory, then on the drive." />
      <div class="stack tight"><Limit v-model="s.t.swap_mb" label="Largest part in disk memory" unit="MB" :min="16" :max="max.swap_mb" :step="16" :disabled="s.t.no_swap" zero="No limit of its own." note="Also counts compressed memory." /><label class="check"><input v-model="s.t.no_swap" type="checkbox" /> Always stay in real memory</label></div>
      <label class="field"><span>Processor cores</span><input v-model="s.t.cores" class="mono" pattern="[0-9,\-]*" placeholder="0-3" /></label>
      <label class="field"><span>Processor share</span><input v-model="s.t.cpu_weight" type="number" min="0" max="10000" /><small>Counts when it is busy. Normal is 100.</small></label>
      <label class="field"><span>Drive share</span><input v-model="s.t.io_weight" type="number" min="0" max="10000" /><small>Counts when it is busy. Normal is 100.</small></label>
      <label class="field"><span>Priority</span><input v-model="s.t.nice" type="number" min="-10" max="19" /><small>-10 is first, 19 is last.</small></label></div>
      <label class="field"><span>Extra environment variables, one NAME=value per line</span><textarea v-model="s.env" class="mono" rows="2" spellcheck="false" /><small v-if="s.hidden?.length">Saved and not shown again: <span translate="no">{{ s.hidden.join(", ") }}</span>. An empty value keeps them.</small></label><button class="btn primary" style="justify-self: end">Save</button></form></Panel>
  <Panel v-if="files" title="Configuration files" note="Passwords and keys show as ‹hidden›. Leave those marks where they are and the real values stay. The last version is kept next to the file."><p v-if="!files.length" class="empty">This app has no files that can be edited here.</p><ul v-else class="list files"><li v-for="x in files" :key="x"><code class="grow break">{{ x }}</code><button class="btn" @click="show(x)">Edit</button></li></ul></Panel>
  <Modal v-if="open" :title="open.path" wide @close="open = null"><form class="stack" @submit.prevent="write"><textarea v-model="open.text" class="mono" rows="22" spellcheck="false" wrap="off" :aria-label="open.path" /><p v-if="open.hidden" class="small dim">{{ open.hidden }} hidden values</p><button class="btn primary end">Save</button></form></Modal>
</template>
<style scoped>.files { max-height: 24rem; overflow-y: auto; }</style>
