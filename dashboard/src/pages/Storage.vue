<script setup>
import { computed, reactive, ref } from "vue";
import { useLoad } from "../lib/store.js";
import { act, get, post, put } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { bytes, deg } from "../lib/format.js";
const { data, error, load } = useLoad("storage", 20);
const flat = (d) => [d, ...(d.children || []).flatMap(flat)];
const drives = computed(() => (data.value?.drives || []).filter((d) => d.type !== "loop" && !d.name.startsWith("zram")));
const parts = (d) => flat(d).filter((x) => x.fstype || x === d && !d.children?.length);
const at = (p) => p.mountpoints?.find(Boolean);
const smart = ref(null), format = ref(null), f = reactive({ fs: "ext4", label: "" });
async function health(d) { smart.value = { name: d.name, ...(await act(() => get("storage/smart/" + d.name))) }; }
const drive = (op, done) => act(() => post("storage/drive", op), done).then(load);
async function erase() {
  const d = format.value, word = `erase ${d.name}`;
  const typed = await ask({ title: `Erase ${d.name}?`, text: `Everything on ${d.model || d.name} (${bytes(d.size)}) will be destroyed. This cannot be undone.`, word, ok: "Erase the drive" });
  if (typed !== word) return;
  if (await act(() => post("storage/drive", { do: "format", device: d.path, fs: f.fs, label: f.label, confirm: word }), "The drive is ready")) format.value = null;
  load();
}
const edit = ref(null);
function editShares() { edit.value = { shares: JSON.parse(JSON.stringify(data.value.shares)), password: "" }; }
async function save() {
  const b = { shares: edit.value.shares.filter((s) => s.name && s.path), password: edit.value.password || null };
  if (await act(() => put("storage/shares", b), "Shared folders saved")) edit.value = null;
  load();
}
</script>
<template>
  <div class="page">
    <h1>Storage</h1><p v-if="error" class="note">{{ error }}</p>
    <Panel v-for="d in drives" :key="d.path" :title="d.model || (d.name.startsWith('mmc') ? 'Memory card' : d.name)" :note="`${d.path} · ${bytes(d.size)}${d.tran ? ' · ' + d.tran : ''}${d.system ? ' · system drive' : ''}`">
      <template #actions><button v-if="d.type === 'disk'" class="btn" @click="health(d)">Health</button><button v-if="!d.system && !d.ro" class="btn danger" @click="format = d; f.label = ''">Erase</button></template>
      <ul class="list"><li v-for="p in parts(d)" :key="p.path">
        <div class="grow" style="min-width: 12rem"><strong class="mono">{{ p.label || p.partlabel || p.name }}</strong> <span class="dim small">{{ p.fstype || "no file system" }} · {{ bytes(p.size) }}</span><div class="small dim break">{{ at(p) || "not mounted" }}</div></div>
        <div v-if="p.space" style="flex: 1 1 12rem"><Meter label="Used" :value="p.space.total - p.space.available" :max="p.space.total" :text="`${bytes(p.space.total - p.space.available)} of ${bytes(p.space.total)}`" /></div>
        <button v-if="!d.system && p.fstype && !at(p)" class="btn" @click="drive({ do: 'mount', device: p.path }, 'Mounted')">Mount</button>
        <button v-if="!d.system && at(p)" class="btn" @click="drive({ do: 'unmount', device: p.path }, 'Safe to unplug')">Eject</button></li></ul>
    </Panel>
    <p v-if="data && !drives.length" class="empty">No drives found.</p>
    <Panel title="Shared folders" note="Folders in the media library or on external drives, for other computers on your network."><template #actions><button class="btn" :disabled="!data" @click="editShares">Edit</button></template>
      <p v-if="data && !data.samba && !data.nfs" class="note">Install <RouterLink to="/apps/samba">Samba</RouterLink> for Windows, macOS and phones, or <RouterLink to="/apps/nfs">NFS</RouterLink> for Linux.</p>
      <p v-if="data && !data.shares.length" class="empty">Nothing is shared.</p>
      <ul class="list"><li v-for="s in data?.shares" :key="s.name"><strong class="mono">{{ s.name }}</strong><span class="grow small dim break">{{ s.path }}</span><span class="pill plain">{{ s.writable ? "read and write" : "read only" }}</span><span v-if="s.smb" class="pill plain">SMB</span><span v-if="s.nfs" class="pill plain">NFS to {{ s.nfs }}</span></li></ul></Panel>
    <Modal v-if="smart" :title="`Health of ${smart.name}`" @close="smart = null"><p v-if="smart.note" class="note">{{ smart.note }}</p><p v-if="smart.message" class="note">{{ smart.message }}</p>
      <dl class="facts"><template v-if="smart.kind === 'disk'"><dt>Self-check</dt><dd>{{ smart.passed == null ? "not reported" : smart.passed ? "passed" : "FAILED: copy your data off this drive" }}</dd><dt>Model</dt><dd>{{ smart.model || "not reported" }}</dd><dt>Temperature</dt><dd>{{ deg(smart.temperature) }}</dd><dt>Hours in use</dt><dd>{{ smart.hours ?? "not reported" }}</dd></template><template v-else><dt>Card</dt><dd>{{ smart.name }}</dd><dt>Maker code</dt><dd>{{ smart.manufacturer }}</dd><dt>Made</dt><dd>{{ smart.date }}</dd></template></dl>
      <div v-if="smart.attributes" class="scroll"><table><thead><tr><th>Reading</th><th class="r">Now</th><th class="r">Worst</th><th class="r">Limit</th><th class="r">Raw</th></tr></thead><tbody><tr v-for="a in smart.attributes" :key="a.id"><td>{{ a.name.replaceAll("_", " ") }}</td><td class="r">{{ a.value }}</td><td class="r">{{ a.worst }}</td><td class="r">{{ a.thresh }}</td><td class="r">{{ a.raw?.string }}</td></tr></tbody></table></div></Modal>
    <Modal v-if="format" :title="`Erase ${format.name}`" @close="format = null"><form class="stack" @submit.prevent="erase"><p class="dim">Creates one empty partition on the whole drive. You confirm in the next step.</p>
      <label class="field"><span>File system</span><select v-model="f.fs"><option value="ext4">ext4: best for this server</option><option value="exfat">exFAT: also works on Windows and macOS</option><option value="btrfs">btrfs: checksums and snapshots</option></select></label>
      <label class="field"><span>Name</span><input v-model="f.label" required maxlength="11" pattern="[A-Za-z0-9_\-]+" /></label><button class="btn danger">Continue</button></form></Modal>
    <Modal v-if="edit" title="Shared folders" wide @close="edit = null"><form class="stack" @submit.prevent="save">
      <fieldset v-for="(s, i) in edit.shares" :key="i" class="panel stack"><div class="grid" style="--min: 13rem"><label class="field"><span>Name</span><input v-model="s.name" required /></label><label class="field"><span>Folder</span><input v-model="s.path" class="mono" required placeholder="/data/media/Shared" /></label><label class="field"><span>NFS clients, such as 192.168.1.0/24</span><input v-model="s.nfs" class="mono" placeholder="off" /></label></div>
        <div class="row"><label class="check"><input v-model="s.smb" type="checkbox" /> SMB</label><label class="check"><input v-model="s.writable" type="checkbox" /> Allow changes</label><button type="button" class="btn danger end" @click="edit.shares.splice(i, 1)">Stop sharing</button></div></fieldset>
      <button type="button" class="btn" @click="edit.shares.push({ name: '', path: '/data/media/', writable: true, smb: true, nfs: '' })">Add a folder</button>
      <label class="field"><span>New SMB password (user name: admin)</span><input v-model="edit.password" type="password" autocomplete="new-password" placeholder="keep the current one" /></label>
      <div class="row"><button class="btn primary end">Save</button></div></form></Modal>
  </div>
</template>
<style scoped>fieldset { margin: 0; }</style>
