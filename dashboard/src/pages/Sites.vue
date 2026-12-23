<script setup>
import { computed, ref, watch } from "vue";
import { useLoad } from "../lib/store.js";
import { act, get, put } from "../lib/api.js";
import { bytes, when } from "../lib/format.js";
const { data, load } = useLoad("sites"), { data: apps } = useLoad("apps"), { data: dep } = useLoad("deployments");
const list = ref([]), email = ref(""), log = ref(null), edit = ref(null);
watch(data, (d) => { if (d) { list.value = d.sites.map((s) => ({ ...s })); email.value = d.email || ""; } });
const targets = computed(() => [...(apps.value || []).filter((a) => a.installed && a.port).map((a) => [`port:${a.port}`, `${a.name} (${a.port})`]), ...(dep.value?.deployments || []).map((d) => [`deploy:${d.name}`, `Deployment ${d.name}`])]);
const save = () => act(() => put("sites", { sites: list.value, email: email.value }), "Sites saved").then((r) => { if (r) edit.value = null; load(); });
function open(i) { const s = i == null ? { host: "", path: "", target: "", tls: "public", lan_only: false } : { ...list.value[i] }; const known = targets.value.some(([t]) => t === s.target); edit.value = { i, s, own: s.target && !known ? s.target : "", pick: known ? s.target : s.target ? "own" : "" }; }
function keep() { const { i, s, own, pick } = edit.value; s.target = pick === "own" ? own : pick; if (i == null) list.value.push(s); else list.value[i] = s; save(); }
const drop = (i) => { list.value.splice(i, 1); save(); };
const tls = { public: "public certificate", internal: "own certificate authority", none: "no encryption" };
</script>
<template>
  <div class="page"><div class="row"><h1 class="grow">Sites</h1><button class="btn primary" :disabled="!data?.caddy" @click="open(null)">Add a site</button></div>
    <p class="dim">Give apps, deployments and folders their own host name with HTTPS.</p><p v-if="data && !data.caddy" class="note">Sites need the web server. Install <RouterLink to="/apps/caddy">Caddy</RouterLink> first.</p>
    <Panel><p v-if="data && !list.length" class="empty">No sites yet.</p><ul class="list"><li v-for="(s, i) in list" :key="s.host + s.path"><div class="grow" style="min-width: 55%"><strong class="mono break">{{ s.host }}{{ s.path }}</strong><p class="small dim">to {{ targets.find(([t]) => t === s.target)?.[1] || s.target }} · {{ tls[s.tls] || tls.public }}{{ s.lan_only ? " · home network only" : "" }}</p></div><button class="btn" @click="open(i)">Edit</button><button class="btn danger" @click="drop(i)">Remove</button></li></ul></Panel>
    <Panel title="Requests" note="The latest visits to your sites. Only the path is kept, never the part after the question mark."><template #actions><button class="btn" :disabled="!data?.caddy" @click="act(() => get('sites/requests')).then((v) => (log = v || []))">{{ log ? "Reload" : "Show" }}</button></template><p v-if="log && !log.length" class="empty">No requests yet.</p><div v-if="log?.length" class="scroll"><table><thead><tr><th>Time</th><th>From</th><th>Site</th><th>Request</th><th class="r">Status</th><th class="r">Size</th><th class="r">Took</th></tr></thead><tbody><tr v-for="(r, i) in log" :key="i"><td class="nowrap">{{ when(r.time) }}</td><td class="mono">{{ r.client }}</td><td>{{ r.host }}</td><td class="mono break">{{ r.method }} {{ r.path }}</td><td class="r">{{ r.status }}</td><td class="r nowrap">{{ bytes(r.bytes) }}</td><td class="r nowrap">{{ Math.round(r.seconds * 1000) }} ms</td></tr></tbody></table></div></Panel>
    <Modal v-if="edit" :title="edit.i == null ? 'Add a site' : 'Edit site'" @close="edit = null"><form class="stack" @submit.prevent="keep"><label class="field"><span>Host name, or :port for a plain port</span><input v-model="edit.s.host" class="mono" required placeholder="photos.example.com" /></label><label class="field"><span>Path (optional)</span><input v-model="edit.s.path" class="mono" placeholder="/api" /></label>
      <label class="field"><span>Shows</span><select v-model="edit.pick" required><option value="" disabled>Choose…</option><option v-for="[v, n] in targets" :key="v" :value="v">{{ n }}</option><option value="own">Something else</option></select></label><label v-if="edit.pick === 'own'" class="field"><span>port:3000, or files:Folder for a folder in the library</span><input v-model="edit.own" class="mono" required /></label>
      <label class="field"><span>Encryption</span><select v-model="edit.s.tls"><option value="public">Public certificate from Let's Encrypt</option><option value="internal">Own certificate authority, for names inside your network</option><option value="none">None (plain HTTP)</option></select><small v-if="edit.s.tls === 'public'">Needs a public name that points here, and port 443 forwarded on your router.</small></label><label v-if="edit.s.tls === 'public'" class="field"><span>Email for certificate warnings (optional, all sites)</span><input v-model="email" type="email" /></label>
      <label class="check"><input v-model="edit.s.lan_only" type="checkbox" /> Only from private networks</label><button class="btn primary">Save</button></form></Modal>
  </div>
</template>
