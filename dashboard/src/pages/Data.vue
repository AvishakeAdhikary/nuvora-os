<script setup>
import { computed, reactive, ref } from "vue";
import { useLoad } from "../lib/store.js";
import { act, del, get, post, put } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { bytes, when, enc } from "../lib/format.js";
const { data: apps } = useLoad("apps"), { data: cols, load: lc } = useLoad("documents");
const tab = ref("App databases"), s = reactive({ app: "", files: null, path: "", tables: null, sql: "", out: null });
const mine = computed(() => (apps.value || []).filter((a) => a.installed && a.has_data));
async function pick() { s.path = ""; s.tables = s.out = null; s.files = (await act(() => get(`apps/${s.app}/databases`))) || []; }
async function open(p) { s.path = p; s.out = null; s.tables = (await act(() => post(`apps/${s.app}/query`, { path: p })))?.tables; }
const run = async () => (s.out = (await act(() => post(`apps/${s.app}/query`, { path: s.path, sql: s.sql }))) || null);
function table(n) { s.sql = `SELECT * FROM "${n.replaceAll('"', '""')}" LIMIT 100`; run(); }
const col = ref(""), docs = ref([]), edit = ref(null);
async function show(c) { col.value = c; docs.value = (await act(() => get("documents?collection=" + enc(c)))) || []; }
async function save() { const e = edit.value; let v; try { v = JSON.parse(e.text); } catch { return void act(() => { throw new Error("This is not valid JSON."); }); } if (await act(() => put(`documents/${enc(e.col)}/${enc(e.key)}`, v), "Saved")) { edit.value = null; lc(); show(e.col); } }
async function drop(d) { if (await ask({ title: `Delete ${d.key}?`, ok: "Delete" })) { await act(() => del(`documents/${enc(col.value)}/${enc(d.key)}`)); lc(); show(col.value); } }
</script>
<template>
  <div class="page"><h1>Databases</h1><div class="tabs"><button v-for="t in ['App databases', 'Documents']" :key="t" :class="{ on: t === tab }" @click="tab = t">{{ t }}</button></div>
    <template v-if="tab === 'App databases'"><Panel title="SQLite databases of your apps" note="For looking only: nothing here can change an app's data."><div class="row"><select v-model="s.app" aria-label="App" style="width: auto" @change="pick"><option value="" disabled>Choose an app</option><option v-for="a in mine" :key="a.id" :value="a.id">{{ a.name }}</option></select></div><p v-if="s.files && !s.files.length" class="empty">This app has no SQLite database.</p><ul class="list" style="margin-top: 1rem"><li v-for="f in s.files" :key="f.path"><span class="grow mono break">{{ f.path }}</span><span class="small dim num">{{ bytes(f.size) }}</span><button class="btn" :class="{ primary: s.path === f.path }" @click="open(f.path)">Open</button></li></ul></Panel>
      <Panel v-if="s.tables" :title="s.path"><div class="row"><button v-for="t in s.tables" :key="t.name" class="btn" translate="no" @click="table(t.name)">{{ t.name }}</button></div><form class="stack" style="margin-top: 1rem" @submit.prevent="run"><textarea v-model="s.sql" class="mono" spellcheck="false" aria-label="SQL" placeholder="SELECT …" /><button class="btn primary" style="justify-self: start">Run</button></form><div v-if="s.out" class="scroll" style="margin-top: 1rem"><table translate="no"><thead><tr><th v-for="c in s.out.columns" :key="c">{{ c }}</th></tr></thead><tbody><tr v-for="(r, i) in s.out.rows" :key="i"><td v-for="(v, j) in r" :key="j" class="mono cell">{{ v === null ? "–" : v }}</td></tr></tbody></table><p v-if="!s.out.rows.length" class="empty">No rows.</p><p v-if="s.out.more" class="small dim">Only the first 500 rows are shown.</p></div></Panel></template>
    <template v-else><Panel title="Documents" note="A small JSON store for your own scripts, at /api/documents/collection/key with an admin token."><template #actions><button class="btn" @click="edit = { col, key: '', text: '{\n}' }">New document</button></template><p v-if="cols && !cols.length" class="empty">Nothing stored.</p><div class="row"><button v-for="c in cols" :key="c.name" class="btn" :class="{ primary: col === c.name }" @click="show(c.name)">{{ c.name }} ({{ c.count }})</button></div><ul class="list" style="margin-top: 1rem"><li v-for="d in docs" :key="d.key"><strong class="grow mono break">{{ d.key }}</strong><span class="small dim">{{ when(d.updated) }}</span><button class="btn" @click="edit = { col, key: d.key, text: JSON.stringify(d.value, null, 2) }">Edit</button><button class="btn danger" @click="drop(d)">Delete</button></li></ul></Panel>
      <Modal v-if="edit" title="Document" wide @close="edit = null"><form class="stack" @submit.prevent="save"><div class="grid"><label class="field"><span>Collection</span><input v-model="edit.col" required /></label><label class="field"><span>Key</span><input v-model="edit.key" required /></label></div><textarea v-model="edit.text" class="mono" rows="12" spellcheck="false" aria-label="JSON" /><button class="btn primary">Save</button></form></Modal></template></div>
</template>
<style scoped>.cell { max-width: 22rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }</style>
