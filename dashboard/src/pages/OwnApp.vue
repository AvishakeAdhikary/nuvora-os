<script setup>
// An app of the owner's own: read a docker command or a Compose file, look at what was understood, change it, install it.
import { reactive, ref } from "vue";
import { useRoute, useRouter } from "vue-router";
import { act, get, post, put } from "../lib/api.js";
import { state } from "../lib/store.js";
const id = useRoute().params.id, router = useRouter();
const text = ref(""), notes = ref([]), hidden = ref([]), f = ref(null), error = ref(""), busy = ref(false), secret = reactive({ on: false });
const most = () => Math.round((state.live?.memory?.total || 0) / 1048576);
const lines = (t) => t.split("\n").map((l) => l.replace(/\r$/, "")).filter((l) => l.trim());
const part = (p = {}) => ({ name: "main", image: "", workdir: "", user: "", memory_mb: 0, folders: [], after: [], ...p, env: Object.entries(p.env || {}).map(([k, v]) => `${k}=${v}`).join("\n"), command: (p.command || []).join("\n"), args: (p.args || []).join("\n") });
const fill = (a) => (f.value = { id: "", name: "", summary: "", port: 0, ports: [], registry_user: "", registry_password: "", ...a, parts: (a.parts || [{}]).map(part) });
if (id) get(`own/${id}`).then((v) => { fill(v.app); hidden.value = v.hidden; }, (e) => (error.value = e.message));
async function read() { const v = await act(() => post("own/import", { text: text.value })); if (v) { fill(v.app); notes.value = v.notes; } }
const kept = (p) => hidden.value.filter((k) => k.startsWith(p.name + ".")).map((k) => k.slice(p.name.length + 1));
const add = () => { let n = 2; while (f.value.parts.some((p) => p.name === `part${n}`)) n++; f.value.parts.push(part({ name: `part${n}` })); };
const rename = (p, name) => { for (const o of f.value.parts) o.after = o.after.map((a) => (a === p.name ? name : a)); p.name = name; };
const drop = (n) => { const [p] = f.value.parts.splice(n, 1); for (const o of f.value.parts) o.after = o.after.filter((a) => a !== p.name); };
const free = (m) => { if (f.value.port === m.host) f.value.port = 0; f.value.ports.splice(f.value.ports.indexOf(m), 1); };
const move = (m, to) => { if (f.value.port && f.value.port === m.host && !m.udp) f.value.port = to; m.host = to; };
async function save() {
  busy.value = true;
  const parts = f.value.parts.map((p) => ({ ...p, command: lines(p.command), args: lines(p.args), env: Object.fromEntries(lines(p.env).filter((l) => l.includes("=")).map((l) => [l.slice(0, l.indexOf("=")).trim(), l.slice(l.indexOf("=") + 1)])) }));
  const v = await act(() => put("own", { ...f.value, parts }));
  busy.value = false;
  if (v?.id) router.push(`/apps/${v.id}`);
}
</script>
<template>
  <div class="page">
    <p class="small"><RouterLink to="/apps">Applications</RouterLink><template v-if="id"> · <RouterLink :to="`/apps/${id}`" translate="no">{{ f?.name || id }}</RouterLink></template></p>
    <h1>{{ id ? "Change your app" : "Add your own app" }}</h1>
    <p class="dim">Runs any container image without Docker. It sees only its own folders and what you share from the media library. It has no access to devices or to this system.</p>
    <p v-if="error" class="note bad" role="alert">{{ error }}</p>
    <Panel v-if="!id" title="Read a command or file" note="Nothing runs yet. This only fills in the form below."><form class="stack" @submit.prevent="read">
      <label class="field"><span>A docker run command, a Compose file, or the name of an image</span><textarea v-model="text" class="mono" rows="7" spellcheck="false" required placeholder="docker run -p 8080:80 nginx:alpine" /></label>
      <div class="row"><button v-if="!f" type="button" class="btn" @click="fill({})">Fill in the form by hand</button><button class="btn primary end">Read</button></div></form>
      <div v-if="notes.length" class="note" role="status" style="margin-top: 1rem"><strong>Different from the original</strong><ul class="notes"><li v-for="n in notes" :key="n">{{ n }}</li></ul></div></Panel>
    <form v-if="f" class="stack" @submit.prevent="save">
      <Panel title="App"><div class="grid"><label class="field"><span>Name</span><input v-model="f.name" required maxlength="60" /></label><label class="field"><span>Description</span><input v-model="f.summary" maxlength="240" /></label></div></Panel>
      <Panel title="Ports" note="Devices in your network reach the app through these. Everything else stays closed.">
        <ul class="list"><li v-for="(m, n) in f.ports" :key="n"><label class="field"><span>On this server</span><input :value="m.host" type="number" min="1024" max="65535" required @change="move(m, +$event.target.value)" /></label><label class="field"><span>In the container</span><input v-model.number="m.to" type="number" min="1" max="65535" required /></label>
          <label class="field"><span>Kind</span><select v-model="m.udp"><option :value="false" translate="no">TCP</option><option :value="true" translate="no">UDP</option></select></label><label v-if="!m.udp" class="check"><input type="checkbox" :checked="f.port === m.host" @change="f.port = $event.target.checked ? m.host : 0" /> Its web page</label><button type="button" class="btn end" @click="free(m)">Remove</button></li></ul>
        <p v-if="!f.ports.length" class="empty">No ports. Nobody can reach this app from the network.</p>
        <div class="row" style="margin-top: 0.9rem"><button type="button" class="btn" @click="f.ports.push({ host: 8080, to: 80, udp: false })">Add a port</button></div></Panel>
      <Panel v-for="(p, n) in f.parts" :key="n" :title="f.parts.length > 1 ? `Container: ${p.name}` : 'Container'"><div class="stack">
        <div class="grid"><label class="field"><span>Image</span><input v-model="p.image" class="mono" required placeholder="ghcr.io/name/app:1.2" /></label><label class="field"><span>Name inside the app</span><input :value="p.name" class="mono" required pattern="[a-z][a-z0-9\-]*" maxlength="30" @change="rename(p, $event.target.value)" /></label>
          <Limit v-model="p.memory_mb" label="Memory limit" unit="MB" :min="32" :max="most()" :step="16" zero="No limit of its own." :note="`This machine has ${most()} MB.`" /></div>
        <label class="field"><span>Variables, one NAME=value per line</span><textarea v-model="p.env" class="mono" :rows="Math.min(12, Math.max(3, p.env.split('\n').length))" spellcheck="false" /><small v-if="kept(p).length">Saved and not shown again: <span translate="no">{{ kept(p).join(", ") }}</span>. An empty value keeps them.</small><small v-else>Values that look like passwords or keys are stored encrypted.</small></label>
        <div class="stack tight"><strong class="small">Folders</strong><p class="small dim">What the app writes anywhere else is gone after a restart.</p>
          <ul class="list"><li v-for="(d, i) in p.folders" :key="i"><label class="field"><span>Where</span><select v-model="d.media"><option :value="false">The app's own data</option><option :value="true">Media library</option></select></label><label class="field"><span>{{ d.media ? "Folder there (empty: all of it)" : "Name" }}</span><input v-model="d.name" class="mono" :required="!d.media" /></label><label class="field grow"><span>Path in the container</span><input v-model="d.path" class="mono" required pattern="/.+" placeholder="/config" /></label><button type="button" class="btn" @click="p.folders.splice(i, 1)">Remove</button></li></ul>
          <div class="row"><button type="button" class="btn" @click="p.folders.push({ name: '', path: '', media: false })">Add a folder</button></div></div>
        <details><summary>More</summary><div class="grid" style="margin-top: 0.8rem">
          <label class="field"><span>Program, one word per line</span><textarea v-model="p.command" class="mono" rows="2" spellcheck="false" /><small>Empty: what the image starts.</small></label><label class="field"><span>Arguments, one per line</span><textarea v-model="p.args" class="mono" rows="2" spellcheck="false" /><small>Empty: what the image uses.</small></label>
          <label class="field"><span>Working folder</span><input v-model="p.workdir" class="mono" /></label><label class="field"><span>User inside the container</span><input v-model="p.user" class="mono" /></label>
          <div v-if="f.parts.length > 1" class="stack tight"><span class="small dim">Starts after</span><label v-for="o in f.parts.filter((o) => o !== p)" :key="o.name" class="check"><input v-model="p.after" type="checkbox" :value="o.name" /> <span translate="no">{{ o.name }}</span></label></div></div></details>
        <button v-if="f.parts.length > 1" type="button" class="btn danger end" @click="drop(n)">Remove this container</button></div></Panel>
      <div class="row"><button type="button" class="btn" :disabled="f.parts.length > 11" @click="add">Add a container</button><label class="check"><input v-model="secret.on" type="checkbox" /> The image is private</label></div>
      <Panel v-if="secret.on" title="Sign-in for the registry" note="Sent only to the registry of the first image, and stored encrypted."><div class="grid"><label class="field"><span>User name</span><input v-model="f.registry_user" autocomplete="off" /></label><label class="field"><span>Password or token</span><input v-model="f.registry_password" type="password" autocomplete="new-password" /></label></div></Panel>
      <p class="note">Only install images from people you trust. NuvoraOS keeps the app apart from the system, but does not check what it does with your data or in your network.</p>
      <div class="row"><button class="btn primary end" :disabled="busy">{{ id ? "Save and restart the app" : "Install" }}</button></div></form>
  </div>
</template>
<style scoped>.list > li { align-items: flex-end; } .notes { margin: 0.4rem 0 0; padding-inline-start: 1.1rem; } .list .field { min-width: 8rem; } summary { cursor: pointer; font-size: 0.9rem; }</style>
