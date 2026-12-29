<script setup>
import { ref } from "vue";
import { useLoad, busy, state } from "../lib/store.js";
import { act, del, get, post, upload } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { enc } from "../lib/format.js";
const { data, load } = useLoad("deployments", 10);
const f = ref(null), log = ref(null), hook = ref(null), sending = ref(null);
const blank = { name: "", runtime: "static", git: "", branch: "", subdir: "", build: "", start: "", port: 9000, memory_mb: 512 };
const edit = (d) => (f.value = { isNew: !d, zip: null, src: d && !d.git ? "zip" : "git", envText: Object.keys(d?.env || {}).map((k) => k + "=").join("\n"), ...blank, ...(d || {}) });
async function save() {
  const { isNew, zip, src, envText, name, runtime, git, branch, subdir, build, start, port, memory_mb } = f.value;
  const env = Object.fromEntries(envText.split("\n").filter((l) => l.includes("=")).map((l) => [l.slice(0, l.indexOf("=")).trim(), l.slice(l.indexOf("=") + 1)]));
  let up = null;
  if (src === "zip" && zip) { sending.value = 0; up = (await act(() => upload("POST", "deployments-upload", zip, (s) => (sending.value = s))))?.upload; sending.value = null; if (!up) return; }
  if (await act(() => post("deployments", { name, runtime, git: src === "git" ? git : "", branch, subdir, build, start, env, port, memory_mb, upload: up }))) f.value = null;
  load();
}
async function drop(d) { if ((await ask({ title: `Remove ${d.name}?`, text: "Its files and data on this server are deleted. The Git repository is not touched.", word: "delete", ok: "Remove" })) === "delete") { await act(() => del("deployments/" + d.name), "Removed"); load(); } }
const doIt = (d, a) => act(() => post(`deployments/${d.name}/${a}`)).then(load);
async function showHook(d) { const r = await act(() => post(`deployments/${d.name}/hook`)); if (r) hook.value = `${location.origin}/api${r.path}`; load(); }
const showLog = async (d) => (log.value = { name: d.name, lines: await act(() => get(`logs?unit=${enc(`nuvora-deploy-${d.name}.service`)}&lines=100`)), build: await act(() => get(`logs?unit=${enc(`nuvora-build-${d.name}.service`)}&lines=100`)) });
const link = (d) => `http://${location.hostname}:${d.port}`;
</script>
<template>
  <div class="page"><div class="row"><h1 class="grow">Deployments</h1><button class="btn primary" @click="edit()">New deployment</button></div>
    <p class="dim">Builds and runs your own web apps from a Git repository or a ZIP file. Each runs in its own sandbox with a memory limit.</p>
    <Panel><p v-if="data && !data.deployments.length" class="empty">Nothing deployed yet.</p><ul class="list"><li v-for="d in data?.deployments" :key="d.name"><div class="grow" style="min-width: 100%"><div class="row"><strong class="mono grow">{{ d.name }}</strong><span class="pill" :class="{ active: 'good', running: 'good', failed: 'bad' }[d.state]">{{ d.runtime === "static" ? "files" : d.state || "stopped" }}</span></div><p class="small dim break">{{ d.runtime }} · port {{ d.port }}{{ d.git ? ` · ${d.git}` : "" }}</p><Meter v-if="busy(d.name)" label="Working" :value="busy(d.name).percent ?? undefined" text="" :sub="busy(d.name).message" /></div>
      <a v-if="d.runtime !== 'static'" class="btn" :href="link(d)" target="_blank" rel="noopener">Open</a><button v-if="d.git" class="btn" @click="doIt(d, 'redeploy')">Deploy again</button><button v-if="d.runtime !== 'static'" class="btn" @click="doIt(d, 'restart')">Restart</button><button v-if="d.runtime !== 'static'" class="btn" @click="showLog(d)">Log</button><button v-if="d.git" class="btn" @click="showHook(d)">{{ d.hook ? "New web hook" : "Web hook" }}</button><button class="btn" @click="edit(d)">Edit</button><button class="btn danger" @click="drop(d)">Remove</button></li></ul></Panel>
    <Modal v-if="f" :title="f.isNew ? 'New deployment' : `Edit ${f.name}`" wide @close="f = null"><form class="stack" @submit.prevent="save"><div class="grid" style="--min: 12rem"><label class="field"><span>Name</span><input v-model="f.name" class="mono" required pattern="[a-z0-9\-]+" :disabled="!f.isNew" /></label><label class="field"><span>Runs with</span><select v-model="f.runtime"><option v-for="r in data.runtimes" :key="r" :value="r">{{ r === "static" ? "Static files (through a site)" : r }}</option></select></label><label class="field"><span>Port</span><input v-model.number="f.port" type="number" min="1024" max="65535" required /></label><Limit v-model="f.memory_mb" label="Memory limit" unit="MB" :min="64" :max="data.memory_max_mb" :step="16" :note="`This machine has ${data.memory_max_mb} MB.`" /></div>
      <div class="tabs"><button type="button" :class="{ on: f.src === 'git' }" @click="f.src = 'git'">Git</button><button type="button" :class="{ on: f.src === 'zip' }" @click="f.src = 'zip'">ZIP file</button></div>
      <div v-if="f.src === 'git'" class="grid"><label class="field"><span>Address</span><input v-model="f.git" class="mono" type="url" pattern="https://.*" required placeholder="https://github.com/me/app.git" /></label><label class="field"><span>Branch (optional)</span><input v-model="f.branch" class="mono" /></label></div><input v-else type="file" accept=".zip" :required="f.isNew" aria-label="ZIP file" @change="f.zip = $event.target.files[0]" /><Meter v-if="sending != null" label="Uploading" :value="sending * 100" :warn="101" :text="Math.round(sending * 100) + '%'" />
      <details><summary>More settings</summary><div class="stack" style="margin-top: 1rem"><label class="field"><span>Folder inside the project</span><input v-model="f.subdir" class="mono" /></label><label class="field"><span>Build command (empty: the usual one)</span><textarea v-model="f.build" class="mono" rows="2" /></label><label class="field"><span>Start command (empty: the usual one; the port is in $PORT)</span><textarea v-model="f.start" class="mono" rows="2" /></label></div></details>
      <label class="field"><span>Variables, one NAME=value per line</span><textarea v-model="f.envText" class="mono" spellcheck="false" /><small v-if="!f.isNew">Saved values are not shown. A name with nothing after the = keeps its saved value.</small></label><button class="btn primary">Deploy</button></form></Modal>
    <Modal v-if="log" :title="`Log of ${log.name}`" wide @close="log = null"><h3>Running</h3><pre class="out">{{ log.lines?.map?.((l) => l.text).join("\n") || "Empty" }}</pre><h3>Last build</h3><pre class="out">{{ log.build?.map?.((l) => l.text).join("\n") || "Empty" }}</pre></Modal>
    <Modal v-if="hook" title="Web hook" @close="hook = null"><p class="dim">Send a POST request to this address to deploy the newest version. Anyone who knows it can do that. It is shown only now.</p><pre class="out">{{ hook }}</pre></Modal>
  </div>
</template>
<style scoped>summary { cursor: pointer; min-height: 2.4rem; display: flex; align-items: center; }</style>
