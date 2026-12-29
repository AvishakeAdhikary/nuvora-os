<script setup>
import { computed, reactive, ref } from "vue";
import { useLoad, state, toast } from "../lib/store.js";
import { act, del, get, post } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { bytes, pct, span, enc } from "../lib/format.js";
const { data, load } = useLoad("cluster", 15), { data: mine, load: loadMine } = useLoad("apps", 30), f = reactive({ name: "", url: "https://", token: "" });
async function add(fingerprint = "") {
  const r = await act(() => post("cluster", { ...f, fingerprint }));
  if (r?.fingerprint) { if (await ask({ title: "Is this the right server?", text: `Compare the start with the fingerprint on the other server's Security page. Its token is only sent if you agree. ${r.fingerprint}`, ok: "It is the same" })) await add(r.fingerprint); return; }
  if (r) { toast("Server added"); Object.assign(f, { name: "", url: "https://", token: "" }); } load();
}
async function drop(n) { if (await ask({ title: `Remove ${n.name}?`, text: "The other server itself is not changed.", ok: "Remove" })) { await act(() => del("cluster/" + enc(n.name))); load(); } }
const open = ref(""), apps = ref([]), far = (n, p) => `cluster/${enc(n)}/node/${p}`;
async function show(n) { if (open.value === n) return void (open.value = ""); const r = await act(() => get(far(n, "apps"))); if (r) { apps.value = r.filter((a) => a.installed); open.value = n; } }
async function run(n, id, what) { await act(() => post(far(n, `apps/${id}/${what}`)), "Asked " + n); setTimeout(async () => { if (open.value === n) apps.value = (await get(far(n, "apps"))).filter((a) => a.installed); }, 2500); }
async function restart(n) { if (await ask({ title: `Restart ${n}?`, text: "Its apps are away for a minute or two.", ok: "Restart" })) act(() => post(far(n, "power/reboot")), "Restarting"); }
const word = { running: "good", starting: "warn", failed: "bad" };
const m = reactive({ from: "", to: "", id: "" }), places = computed(() => ["", ...(data.value || []).filter((n) => n.manage).map((n) => n.name)]);
const theirs = ref([]);
async function pick() { m.id = ""; theirs.value = m.from ? ((await act(() => get(far(m.from, "apps")))) || []) : []; }
const movable = computed(() => (m.from ? theirs.value : mine.value || []).filter((a) => a.installed && a.has_data));
async function move() {
  const a = movable.value.find((x) => x.id === m.id);
  if (await ask({ title: `Move ${a.name} to ${m.to || "this server"}?`, text: "The app pauses, its data and settings are copied, and it starts on the other server. The old copy is turned off and its data stays until you remove it. Files in the library are not copied.", ok: "Move" })) await act(() => post("cluster-move", { ...m }), "Moving");
  setTimeout(loadMine, 3000);
}
const cams = ref(null);
async function cameras() { const all = await Promise.all((data.value || []).filter((n) => !n.status.error && n.manage).map(async (n) => ((await get(far(n.name, "cameras")).catch(() => null))?.cameras || []).map((c) => ({ server: n.name, name: c.name, base: `/api/${far(n.name, "cameras")}/${enc(c.name)}` })))); const own = ((await get("cameras").catch(() => null))?.cameras || []).map((c) => ({ server: "", name: c.name, base: `/api/cameras/${enc(c.name)}` })); cams.value = [...own, ...all.flat()]; }
const live = ref(null), t = Date.now();
</script>
<template>
  <div class="page"><div class="row"><h1 class="grow">Cluster</h1><button class="btn" @click="cameras">All cameras</button></div><p class="dim">Watch and manage your other NuvoraOS servers from here, and move apps between them.</p>
    <div class="grid"><Panel v-for="n in data" :key="n.name" :title="n.name" :note="n.url"><p v-if="n.status.error" class="note">{{ n.status.error }}</p><div v-else class="stack"><Meter label="Processor" :value="n.status.point?.cpu" :text="pct(n.status.point?.cpu)" /><Meter label="Memory" :value="n.status.point?.memory" :text="pct(n.status.point?.memory)" /><p class="small dim">Version {{ n.status.version }} · up {{ span(n.status.uptime) }} · {{ bytes(n.status.space?.data?.available) }} free</p><p v-if="!n.manage" class="small dim">Its token may only read. Add the server again with a token of the type admin to manage it.</p></div>
        <ul v-if="open === n.name" class="list" style="margin-top: 0.8rem"><li v-for="a in apps" :key="a.id"><strong class="grow">{{ a.name }}</strong><span class="pill" :class="word[a.state]">{{ a.state }}</span><button v-if="a.installed.outdated" class="btn" @click="run(n.name, a.id, 'update')">Update</button><button v-if="a.installed.enabled" class="btn" @click="run(n.name, a.id, 'restart')">Restart</button><button class="btn" @click="run(n.name, a.id, a.installed.enabled ? 'disable' : 'enable')">{{ a.installed.enabled ? "Turn off" : "Turn on" }}</button></li><li v-if="!apps.length" class="dim">Nothing is installed yet.</li></ul>
        <div class="row" style="margin-top: 1rem"><button v-if="n.manage" class="btn" :aria-expanded="open === n.name" @click="show(n.name)">Apps</button><a class="btn" :href="n.url" target="_blank" rel="noopener">Open</a><button v-if="n.manage" class="btn" @click="restart(n.name)">Restart</button><button class="btn danger end" @click="drop(n)">Remove</button></div></Panel></div><p v-if="data && !data.length" class="empty">No other servers yet.</p>
    <Panel v-if="places.length > 1" title="Move an app"><form class="grid" style="align-items: end" @submit.prevent="move"><label class="field"><span>From</span><select v-model="m.from" @change="pick"><option v-for="p in places" :key="p" :value="p">{{ p || "This server" }}</option></select></label><label class="field"><span>App</span><select v-model="m.id" required><option v-for="a in movable" :key="a.id" :value="a.id">{{ a.name }}</option></select></label><label class="field"><span>To</span><select v-model="m.to"><option v-for="p in places" :key="p" :value="p">{{ p || "This server" }}</option></select></label><button class="btn primary" :disabled="m.from === m.to || state.jobs.some((j) => j.state === 'running' && j.subject.startsWith('move-'))">Move</button></form></Panel>
    <Panel title="Add a server" note="On the other server, make a token on the page Your account: “read” to watch it, “ai” to use its AI, “admin” to manage it."><form class="grid" style="align-items: end" @submit.prevent="add()"><label class="field"><span>Name</span><input v-model="f.name" required pattern="[^\/]+" /></label><label class="field"><span>Address</span><input v-model="f.url" class="mono" type="url" required /></label><label class="field"><span>Token</span><input v-model="f.token" type="password" required autocomplete="off" /></label><button class="btn primary">Add</button></form></Panel>
    <Modal v-if="cams" title="All cameras" wide @close="cams = live = null"><video v-if="live" :src="live.base + '/live.mp4'" autoplay muted playsinline controls /><p v-if="!cams.length" class="empty">No cameras yet.</p><div class="grid"><button v-for="c in cams" :key="c.base" class="shot" @click="live = c"><img :src="`${c.base}/still.jpg?t=${t}`" :alt="c.name" loading="lazy" /><span class="small">{{ c.name }} <span class="dim">{{ c.server }}</span></span></button></div></Modal></div>
</template>
<style scoped>.shot { display: grid; gap: 0.4rem; padding: 0; border: 0; background: none; color: inherit; cursor: pointer; text-align: start; } img, video { width: 100%; border-radius: 9px; background: var(--muted); display: block; } video { max-height: 60vh; margin-bottom: 1rem; }</style>
