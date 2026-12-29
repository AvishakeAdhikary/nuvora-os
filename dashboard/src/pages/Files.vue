<script setup>
import { computed, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { Folder, File as FileIcon, Upload, FolderPlus, ArrowUp } from "@lucide/vue";
import { act, get, post, upload } from "../lib/api.js";
import { toast } from "../lib/store.js";
import { ask } from "../lib/ask.js";
import { bytes, when, enc } from "../lib/format.js";
const route = useRoute(), router = useRouter();
const path = computed(() => route.query.path || "");
const data = ref(null), error = ref(""), q = ref(""), found = ref(null), marked = ref(new Set()), view = ref(null), sending = ref(null), over = ref(false), picker = ref();
const join = (n) => (path.value ? `${path.value}/${n}` : n);
async function load() {
  marked.value = new Set(); found.value = null;
  try { data.value = await get(path.value ? "files?path=" + enc(path.value) : "files"); error.value = ""; } catch (e) { error.value = e.message; }
}
watch(path, load, { immediate: true });
const go = (p) => router.push({ query: p ? { path: p } : {} });
const up = computed(() => { const s = path.value.split("/"); s.pop(); return s[0] === "drives" && s.length === 1 ? "" : s.join("/"); });
const rows = computed(() => found.value || [...(data.value?.entries || [])].sort((a, b) => b.dir - a.dir || a.name.localeCompare(b.name, undefined, { numeric: true })));
const full = (e) => (e.path ? join(e.path) : join(e.name));
const url = (e, dl) => `/api/files/content?path=${enc(full(e))}${dl ? "&download=true" : ""}`;
const kind = (n) => ({ jpg: "img", jpeg: "img", png: "img", gif: "img", webp: "img", svg: "img", avif: "img", mp4: "video", webm: "video", mkv: "video", mov: "video", mp3: "audio", flac: "audio", ogg: "audio", m4a: "audio", wav: "audio", txt: "text", md: "text", log: "text", json: "text", srt: "text", yml: "text", yaml: "text", csv: "text", ini: "text", conf: "text" })[n.split(".").pop().toLowerCase()];
async function open(e) {
  if (e.dir) return go(full(e));
  const k = kind(e.name);
  if (!k || (k === "text" && e.size > 1e6)) return void (location.href = url(e, true));
  view.value = { e, k, text: k === "text" ? await act(async () => (await fetch(url(e))).text()) : "" };
}
async function search() { found.value = q.value ? await act(() => get(`files/search?path=${enc(path.value || "library")}&q=${enc(q.value)}`)) || null : null; }
async function send(list) {
  for (const f of list) {
    sending.value = { name: f.name, share: 0 };
    try { await upload("PUT", "files/content?path=" + enc(join(f.name)), f, (s) => (sending.value.share = s)); } catch (e) { toast(`${f.name}: ${e.message}`, "bad"); }
  }
  sending.value = null; load();
}
async function mkdir() { const n = await ask({ title: "New folder", input: "Name", ok: "Create" }); if (n) { await act(() => post("files", { op: "mkdir", path: join(n) })); load(); } }
async function rename(e) { const to = await ask({ title: `Move or rename ${e.name}`, text: `Give a new name, or a path such as library/Movies/${e.name}.`, input: "New name or path", ok: "Move" }); if (to) { await act(() => post("files", { op: "move", path: full(e), to: to.includes("/") ? to : join(to) }), "Moved"); load(); } }
async function remove() {
  const list = rows.value.filter((e) => marked.value.has(e.name)), dir = list.some((e) => e.dir);
  const a = await ask({ title: `Delete ${list.length === 1 ? list[0].name : list.length + " items"}?`, text: dir ? "Folders are deleted with everything in them. There is no recycle bin." : "There is no recycle bin.", word: dir ? "delete" : undefined, ok: "Delete" });
  if (!a) return;
  for (const e of list) if (!(await act(() => post("files", { op: "delete", path: full(e), confirm: dir ? "delete" : "" })))) break;
  load();
}
function mark(e) { const s = new Set(marked.value); s.delete(e.name) || s.add(e.name); marked.value = s; }
const one = computed(() => marked.value.size === 1 && rows.value.find((e) => marked.value.has(e.name)));
</script>
<template>
  <div class="page" @dragover.prevent="over = !!path" @dragleave="over = false" @drop.prevent="over = false; path && send($event.dataTransfer.files)">
    <h1>Files</h1><p v-if="error" class="note">{{ error }}</p>
    <div v-if="!path" class="grid"><Panel v-for="r in data?.roots" :key="r.name" :title="r.label" :note="r.private ? 'Only you see these files, apart from the administrator of the server.' : ''"><Meter v-if="r.space" label="Used" :value="r.space.total - r.space.available" :max="r.space.total" :text="`${bytes(r.space.available)} free`" /><button class="btn" style="margin-top: 1rem" @click="go(r.name)">Open</button></Panel></div>
    <Panel v-else :class="{ over }">
      <div class="row bar"><button class="btn icon" aria-label="Up one folder" @click="go(up)"><ArrowUp /></button>
        <nav class="grow mono break" aria-label="Folder"><template v-for="(s, i) in path.split('/')" :key="i"><span v-if="i"> / </span><a href="#" @click.prevent="go(path.split('/').slice(0, i + 1).join('/'))">{{ s }}</a></template></nav>
        <form role="search" @submit.prevent="search"><input v-model="q" type="search" placeholder="Search here" aria-label="Search in this folder" @input="q || (found = null)" /></form>
        <button class="btn" @click="mkdir"><FolderPlus /><span class="hide-s">Folder</span></button><button class="btn primary" @click="picker.click()"><Upload />Upload</button><input ref="picker" type="file" multiple hidden @change="send([...$event.target.files]); $event.target.value = ''" /></div>
      <Meter v-if="sending" :label="`Uploading ${sending.name}`" :value="sending.share * 100" :warn="101" :text="Math.round(sending.share * 100) + '%'" />
      <div v-if="marked.size" class="row bar"><span class="dim small">{{ marked.size }} selected</span><button v-if="one" class="btn" @click="rename(one)">Move or rename</button><a v-if="one" class="btn" :href="one.dir ? `/api/files/zip?path=${enc(full(one))}` : url(one, true)">Download{{ one.dir ? " as ZIP" : "" }}</a><button class="btn danger" @click="remove">Delete</button></div>
      <ul class="list"><li v-for="e in rows" :key="e.path || e.name"><label class="tick"><input type="checkbox" :checked="marked.has(e.name)" :disabled="!!found" :aria-label="`Select ${e.name}`" @change="mark(e)" /></label>
        <button class="name grow" translate="no" @click="open(e)"><Folder v-if="e.dir" /><FileIcon v-else /><span class="break">{{ e.path || e.name }}</span></button><span class="small dim num hide-s">{{ when(e.time) }}</span><span class="small dim num size">{{ e.dir ? "" : bytes(e.size) }}</span></li></ul>
      <p v-if="data && !rows.length" class="empty">{{ found ? "Nothing matches." : "This folder is empty. Drop files here to upload them." }}</p>
    </Panel>
    <Modal v-if="view" :title="view.e.name" wide @close="view = null"><img v-if="view.k === 'img'" :src="url(view.e)" :alt="view.e.name" /><video v-else-if="view.k === 'video'" :src="url(view.e)" controls autoplay /><audio v-else-if="view.k === 'audio'" :src="url(view.e)" controls autoplay /><pre v-else class="out">{{ view.text }}</pre><a class="btn" :href="url(view.e, true)">Download</a></Modal>
  </div>
</template>
<style scoped>
.bar { margin-bottom: 0.9rem; } .over { border-color: var(--signal); } form { width: 13rem; }
.name { display: flex; align-items: center; gap: 0.7rem; min-height: 2.5rem; min-width: 60%; padding: 0; background: none; border: 0; color: inherit; font: inherit; text-align: start; cursor: pointer; } .name:hover { color: var(--signal-pale); } .name svg { flex: none; width: 1.1rem; color: var(--muted-foreground); }
.list > li { padding: 0.2rem 0; flex-wrap: nowrap; } .size { width: 5rem; text-align: end; } .tick { display: grid; place-items: center; min-height: 2.5rem; }
.tick input { width: 1.2rem; height: 1.2rem; border-radius: 5px; } .tick input::after { display: none; } .tick input:checked { box-shadow: inset 0 0 0 3px var(--background-elevated); }
img, video { max-width: 100%; max-height: 70vh; margin: auto; } audio { width: 100%; }
@media (max-width: 640px) { form { width: 100%; order: 5; } }
</style>
