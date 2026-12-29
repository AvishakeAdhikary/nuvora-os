<script setup>
import { computed, reactive, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { useLoad, toast, busy, state, appLink, can, canApp } from "../lib/store.js";
import { act, get, post, put } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { bytes, ago } from "../lib/format.js";
import AppAdvanced from "../ui/AppAdvanced.vue";
const id = useRoute().params.id, router = useRouter();
const { data, error, load } = useLoad("apps", 8);
const a = computed(() => data.value?.find((x) => x.id === id));
const job = computed(() => busy(id)), failed = computed(() => { const j = state.jobs.find((x) => x.subject === id); return j?.state === "failed" ? j : null; });
const form = reactive({}), more = ref(false), agree = ref(false), auto = ref(false), login = ref(null), logs = ref(null);
let filled = "";
watch(a, (x) => {
  const key = x && `${x.id}${!!x.installed}`;
  if (!x || filled === key) return;
  filled = key; auto.value = !!x.installed?.auto_update;
  for (const s of x.settings) { const v = x.installed?.settings[s.key]; form[s.key] = typeof v === "string" ? v : s.secret ? "" : s.default; }
}, { immediate: true });
const link = computed(() => appLink(a.value));
const gate = ref("off"), setGate = () => act(() => put(`apps/${id}/gate`, { gate: gate.value }), "Saved").then(load);
watch(() => a.value?.installed?.gate, (n) => (gate.value = ["off", "see", "change"][n || 0]), { immediate: true });
const run = (what) => act(() => post(`apps/${id}/${what}`)).then(load);
// Leave an untouched secret out, so that saving other settings does not empty it.
const values = () => Object.fromEntries(a.value.settings.filter((s) => !(s.secret && !form[s.key])).map((s) => [s.key, form[s.key]]));
const install = () => act(() => post(`apps/${id}/install`, { settings: { ...values(), ...(a.value.accept ? { accept: "yes" } : {}) } }));
const save = () => act(() => post(`apps/${id}/settings`, { settings: values(), auto_update: auto.value }), "Saved").then(load);
async function remove() {
  const r = await ask({ title: `Remove ${a.value.name}?`, text: "The program is removed. Its data stays on the server, so you can install it again later.", ok: "Remove" });
  if (r) await act(() => post(`apps/${id}/remove`, {}));
}
async function wipe() {
  if ((await ask({ title: `Remove ${a.value.name} and its data?`, text: "Everything this app stored is deleted, including its accounts and settings. Files in the media library stay.", word: "delete", ok: "Delete everything" })) === "delete") { await act(() => post(`apps/${id}/remove`, { delete_data: true, confirm: "delete" })); router.push("/apps"); }
}
const showLogin = async () => (login.value = await act(() => post(`apps/${id}/login`)));
const showLogs = async () => (logs.value = await act(() => get(`logs?app=${id}&lines=150`)));
const copy = (t) => act(() => navigator.clipboard.writeText(t), "Copied");
const how = { builtin: "Debian package in the system image", system: "Debian package in the system image", archive: "The project's own ARM64 release", oci: "The project's container image, unpacked and run by systemd (no Docker)", container: "A container image that you chose, run without Docker" };
const own = computed(() => a.value.method === "container");
async function look() { const v = await act(() => post(`own/${id}/check`)); if (v) { toast(v.newer ? "There is a newer image." : "This is the newest image."); load(); } }
const word = { running: "good", starting: "warn", failed: "bad" };
const usual = computed(() => a.value.settings.filter((s) => more.value || !s.advanced));
// The same sum as in the helper: an image is held twice for a moment while it is unpacked.
const short = computed(() => { const x = a.value, free = state.over?.space?.data?.available; if (!x || x.installed || !x.disk_mb || free == null || !["oci", "archive"].includes(x.method)) return null; const need = x.disk_mb * 2 + 200; return free / 1048576 < need ? { need, free: Math.floor(free / 1048576) } : null; });
const places = { auto: "Automatic", npu: "NPU", gpu: "GPU", video: "Video engine", cpu: "Processor" };
const tongues = { en: "English", hi: "हिन्दी", bn: "বাংলা", zh: "中文" };
</script>
<template>
  <div class="page">
    <p class="small"><RouterLink to="/apps">Applications</RouterLink></p>
    <p v-if="error" class="note">{{ error }}</p><p v-else-if="!data" class="empty">Loading…</p><p v-else-if="!a" class="note">There is no application called {{ id }}.</p>
    <template v-if="a">
      <div class="row"><h1>{{ a.name }}</h1><span class="pill" :class="word[a.state]">{{ a.state }}</span><div class="row end">
        <template v-if="a.installed"><a v-if="link && a.state === 'running'" class="btn primary" :href="link" target="_blank" rel="noopener">Open</a>
          <button v-if="a.installed.outdated" class="btn primary" :disabled="!!job" @click="run('update')">Update to {{ a.version }}</button><RouterLink v-if="own && can('apps', 2)" class="btn" :to="`/apps/${id}/edit`">Change</RouterLink><button class="btn" :disabled="!!job" @click="run('restart')">Restart</button>
          <button class="btn" :disabled="!!job" @click="run(a.installed.enabled ? 'disable' : 'enable')">{{ a.installed.enabled ? "Turn off" : "Turn on" }}</button></template></div></div>
      <p class="dim">{{ a.summary }}</p>
      <Panel v-if="job"><Meter :label="job.title" :value="job.percent ?? undefined" :warn="101" :text="job.percent == null ? 'working' : job.percent + '%'" :sub="job.message" /></Panel>
      <Panel v-else-if="failed" title="The last change did not work"><pre class="out">{{ failed.message }}</pre></Panel>
      <p v-if="a.notice" class="note">{{ a.notice }}</p>
      <Panel v-if="!a.installed || (a.settings.length && !own)" :title="a.installed ? 'Settings' : 'Install'"><form class="stack" @submit.prevent="a.installed ? save() : install()">
        <div v-if="a.settings.length" class="grid"><label v-for="s in usual" :key="s.key" class="field"><span>{{ s.label }}</span><select v-if="s.choices.length" v-model="form[s.key]"><option v-for="c in s.choices" :key="c" :value="c" translate="no">{{ (s.key === "language" && tongues[c]) || (s.device && places[c]) || c }}</option></select>
          <input v-else v-model="form[s.key]" :type="s.secret ? 'password' : 'text'" :required="s.required && !a.installed?.settings[s.key]?.set" :placeholder="a.installed?.settings[s.key]?.set ? 'saved; type to replace' : ''" autocomplete="off" /><small v-if="s.note">{{ s.note }}</small></label></div>
        <label v-if="!a.installed && a.accept" class="check"><input v-model="agree" type="checkbox" required /> <span>{{ a.accept }}</span></label>
        <div class="row"><span v-if="!a.installed" class="small dim">Needs {{ a.ram_mb[0] }} to {{ a.ram_mb[1] }} MB of memory{{ a.disk_mb ? ` and about ${a.disk_mb} MB of space` : "" }}.</span><label v-else class="check"><input v-model="auto" type="checkbox" /> Update automatically</label><button class="btn primary end" :disabled="!!job || !!short">{{ a.installed ? "Save" : "Install" }}</button></div><p v-if="short" class="note">This needs about {{ short.need }} MB free while it installs, but only {{ short.free }} MB are free. Remove something, or move an app or the media library to another drive. <RouterLink to="/storage">Storage</RouterLink></p></form></Panel>
      <Panel v-else title="Updates"><div class="row"><label class="check"><input v-model="auto" type="checkbox" @change="save" /> Update automatically</label><button v-if="own && can('apps', 2)" class="btn end" :disabled="!!job" @click="look">Look for a newer image</button></div></Panel>
      <Panel v-if="a.installed && a.port && !a.local && canApp(id, 2)" title="Who can open its page"><label class="field"><span>Sign-in to the dashboard</span><select v-model="gate" @change="setGate"><option value="off">Not needed: everybody in your network</option><option value="see">Everybody who can see this app</option><option value="change">Only who can change this app</option></select><small>The dashboard then checks who it is before the page opens. The app's own login stays. Phone and TV apps cannot sign in here, so leave this off for apps they use.</small></label></Panel>
      <Panel v-if="a.installed && a.has_login" title="First login"><div v-if="login" class="row"><code>{{ login.username }}</code><code class="break">{{ login.password }}</code><button class="btn" @click="copy(login.password)">Copy password</button></div><button v-else class="btn" @click="showLogin">Show the generated login</button><p class="small dim" style="margin-top: 0.6rem">If you changed the password in the app, this one no longer works.</p></Panel>
      <Panel v-if="a.installed" title="Processes"><ul class="list"><li v-for="s in a.services" :key="s.unit"><span class="grow break small">{{ s.unit }}</span><span class="small dim num">{{ s.memory ? bytes(s.memory) : "" }}</span><span v-if="s.restarts" class="small dim">{{ s.restarts }} restarts</span><span class="pill" :class="{ active: 'good', failed: 'bad', activating: 'warn' }[s.state]">{{ s.detail }}</span></li></ul>
        <div class="row" style="margin-top: 0.9rem"><button class="btn" @click="showLogs">{{ logs ? "Reload the log" : "Show the log" }}</button></div><pre v-if="logs" class="out" style="margin-top: 0.8rem">{{ logs.map((l) => l.text).join("\n") || "The log is empty." }}</pre></Panel>
      <div v-if="a.installed" class="row"><button class="btn" :aria-expanded="more" @click="more = !more">{{ more ? "Hide the advanced settings" : "Advanced settings" }}</button></div><AppAdvanced v-if="more && a.installed" :id="id" />
      <Panel title="About"><dl class="facts"><dt>Version</dt><dd>{{ a.installed?.version || a.version }}</dd><template v-if="a.licence"><dt>Licence</dt><dd>{{ a.licence }}</dd></template><dt>Runs from</dt><dd>{{ how[a.method] }}</dd><dt>Ports</dt><dd>{{ [a.port && `${a.port}${a.local ? " (this server only)" : ""}`, ...a.tcp, ...a.udp.map((p) => p + "/udp")].filter(Boolean).join(", ") || "none" }}</dd><template v-if="a.website"><dt>Website</dt><dd><a :href="a.website" target="_blank" rel="noopener">{{ a.website.replace("https://", "") }}</a></dd></template></dl>
        <div v-if="a.installed" class="row" style="margin-top: 1rem"><button v-if="a.installed.previous" class="btn" :disabled="!!job" @click="run('rollback')">Go back to {{ a.installed.previous }}</button><button class="btn danger end" :disabled="!!job" @click="remove">Remove</button><button v-if="a.has_data" class="btn danger" :disabled="!!job" @click="wipe">Remove with data</button></div></Panel>
    </template>
  </div>
</template>
