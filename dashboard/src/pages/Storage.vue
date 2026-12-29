<script setup>
import { computed, reactive, ref, watch } from "vue";
import { owner, npu, pc, useLoad, busy } from "../lib/store.js";
import { act, get, post, put } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { bytes, deg } from "../lib/format.js";
import Remotes from "../ui/Remotes.vue";
import Install from "../ui/Install.vue";
const { data, error, load } = useLoad("storage", 20);
const flat = (d) => [d, ...(d.children || []).flatMap(flat)];
const drives = computed(() => (data.value?.drives || []).filter((d) => d.type === "disk" && !d.name.startsWith("zram")));
const parts = (d) => flat(d).filter((x) => x.fstype || x === d && !d.children?.length);
const at = (p) => p.at;
const smart = ref(null), format = ref(null), f = reactive({ fs: "ext4", label: "" });
async function health(d) { smart.value = { name: d.name, ...(await act(() => get("storage/smart/" + d.name))) }; }
const isPart = (p) => p.type === "part";
const mb = (n) => Math.floor((n || 0) / 1048576);
const drive = (op, done) => act(() => post("storage/drive", op), done).then(load);
async function erase() {
  const d = format.value, word = `erase ${d.name}`;
  const typed = await ask({ title: `Erase ${d.name}?`, text: `Everything on ${d.model || d.name} (${bytes(d.size)}) will be destroyed. This cannot be undone.`, word, ok: "Erase the drive" });
  if (typed !== word) return;
  if (await act(() => post("storage/drive", { do: "format", device: d.name, fs: f.fs, label: f.label, confirm: word, seen: d.size }), "The drive is ready")) format.value = null;
  load();
}
// Partitions
const fresh = ref(null);
const partition = (d) => (fresh.value = { d, size: mb(d.gap), fs: "ext4", label: "" });
async function create() {
  const n = fresh.value;
  if (await act(() => post("storage/drive", { do: "create", device: n.d.name, size_mb: n.size >= mb(n.d.gap) ? 0 : n.size, fs: n.fs, label: n.label, seen: n.d.size }), "The partition is ready")) fresh.value = null;
  load();
}
async function remove(p) {
  const word = `erase ${p.name}`;
  if ((await ask({ title: `Delete ${p.name}?`, text: `Everything on ${p.label || p.name} (${bytes(p.size)}) will be destroyed. This cannot be undone.`, word, ok: "Delete the partition" })) === word) drive({ do: "delete", device: p.name, confirm: word, seen: p.size }, "Deleted");
}
// Apps and the media library can live on another drive.
const homes = computed(() => drives.value.filter((d) => !d.system).flatMap(parts).filter((p) => p.uuid && at(p)?.startsWith("/media/") && ["ext4", "btrfs", "f2fs"].includes(p.fstype)));
const moving = ref(null);
const place = (w) => { const u = data.value?.places?.[w]; if (!u) return "System drive"; const p = drives.value.flatMap(flat).find((x) => x.uuid === u); return p ? p.label || p.name : "a drive that is not connected"; };
async function move() {
  const m = moving.value;
  if (await act(() => post("storage/move", { what: m.what, device: m.to }))) moving.value = null;
}
// Disk memory
const mem = reactive({ place: "", size: 0 });
const spots = computed(() => [
  ...drives.value.filter((d) => !d.system).flatMap(parts).filter((p) => p.kept && p.memory_max_mb >= data.value.memory.smallest_mb).map((p) => ({ id: `drive:${p.uuid}`, name: `A file on ${p.label || p.name}`, max: p.memory_max_mb })),
  ...drives.value.filter((d) => !d.system).flatMap(parts).filter((p) => isPart(p) && p.partuuid && (p.memory || (!at(p) && !p.kept))).map((p) => ({ id: `partition:${p.partuuid}`, name: `The whole partition ${p.name} (${bytes(p.size)})`, part: p })),
  ...(data.value?.memory.card_max_mb >= data.value?.memory.smallest_mb ? [{ id: "card", name: "A file on the system drive", max: data.value.memory.card_max_mb }] : []),
]);
const spot = computed(() => spots.value.find((s) => s.id === mem.place));
let filled = false;
watch(data, (d) => { if (!d || filled) return; filled = true; mem.place = d.memory.saved.place || ""; mem.size = d.memory.saved.size_mb || 1024; });
async function setMemory(on) {
  let confirm = "";
  if (on && spot.value?.part && !spot.value.part.memory) {
    const word = `erase ${spot.value.part.name}`;
    confirm = await ask({ title: `Use ${spot.value.part.name} as disk memory?`, text: "Everything on this partition will be destroyed. This cannot be undone.", word, ok: "Use it as memory" });
    if (confirm !== word) return;
  }
  await act(() => put("storage/memory", { memory: { on, place: mem.place, size_mb: spot.value?.part ? 0 : Math.min(mem.size, spot.value?.max || mem.size) }, confirm }), on ? "Disk memory is on" : "Disk memory is off");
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
    <Install v-if="pc && owner" />
    <Panel v-for="d in drives" :key="d.path" :title="d.model || (d.name.startsWith('mmc') ? 'Memory card' : d.name)" :note="`${d.path} · ${bytes(d.size)}${d.tran ? ' · ' + d.tran : ''}${d.system ? ' · system drive' : ''}`">
      <template #actions><button v-if="d.type === 'disk'" class="btn" @click="health(d)">Health</button><button v-if="!d.system && !d.ro && d.gap && (d.pttype || !d.fstype)" class="btn" @click="partition(d)">New partition</button><button v-if="!d.system && !d.ro" class="btn danger" @click="format = d; f.label = ''">Erase</button></template>
      <ul class="list"><li v-for="p in parts(d)" :key="p.path">
        <div class="grow" style="min-width: 12rem"><strong class="mono">{{ p.label || p.partlabel || p.name }}</strong> <span class="dim small">{{ p.fstype || "no file system" }} · {{ bytes(p.size) }}</span><div class="small dim break">{{ p.memory && !at(p) ? "used as disk memory" : at(p) || "not mounted" }}</div><div v-if="p.holds?.length" class="small dim">Holds: <span translate="no">{{ p.holds.join(", ") }}</span></div></div>
        <div v-if="p.space" style="flex: 1 1 12rem"><Meter label="Used" :value="p.space.total - p.space.available" :max="p.space.total" :text="`${bytes(p.space.total - p.space.available)} of ${bytes(p.space.total)}`" /></div>
        <label v-if="!d.system && p.uuid && (at(p)?.startsWith('/media/') || p.kept)" class="check"><input type="checkbox" :checked="p.kept" @change="drive({ do: 'keep', device: p.name, on: $event.target.checked }, 'Saved')" /> After every start</label>
        <button v-if="!d.system && p.behind && ['ext4', 'btrfs'].includes(p.fstype)" class="btn" @click="drive({ do: 'enlarge', device: p.name, seen: p.size }, 'Enlarged')">Enlarge by {{ bytes(p.behind) }}</button>
        <button v-if="!d.system && isPart(p) && !at(p) && !p.memory && !d.ro" class="btn danger" @click="remove(p)">Delete</button>
        <button v-if="!d.system && p.fstype && !at(p) && !p.memory" class="btn" @click="drive({ do: 'mount', device: p.name }, 'Mounted')">Mount</button>
        <button v-if="!d.system && at(p)" class="btn" @click="drive({ do: 'unmount', device: p.name }, 'Safe to unplug')">Eject</button></li></ul>
      <div v-if="d.system && data.card_unused != null" class="row small" style="margin-top: 0.8rem"><span class="dim grow">{{ data.card_unused > 16777216 ? `${bytes(data.card_unused)} of this drive are not used yet.` : "NuvoraOS uses the whole drive." }}</span><button v-if="data.card_unused > 16777216" class="btn primary" @click="drive({ do: 'grow' }, 'NuvoraOS uses the whole drive now')">Grow now</button></div>
    </Panel>
    <p v-if="data && !drives.length" class="empty">No drives found.</p>
    <Remotes />
    <Panel v-if="data" title="Where apps and media live" note="Moving copies everything, compares the copy with the original, and only then deletes the original. What uses it stops for that time.">
      <p v-if="busy('media')" class="stack"><Meter label="Move the media library" :value="busy('media').percent ?? undefined" :warn="101" text="" :sub="busy('media').message" /></p>
      <ul class="list"><li v-for="w in ['media', ...data.apps]" :key="w"><strong v-if="w === 'media'" class="grow">Media library</strong><strong v-else class="mono grow">{{ w }}</strong><span class="pill" :class="{ plain: !data.places[w] }">{{ place(w) }}</span><button class="btn" :disabled="!!busy(w) || (!homes.length && !data.places[w])" @click="moving = { what: w, to: data.places[w] ? '' : homes[0]?.name }">Move</button></li></ul>
      <p v-if="!homes.length" class="note">To move something, connect a drive with ext4 or btrfs and mount it.</p></Panel>
    <Panel v-if="data" title="Disk memory" note="Programs that do nothing at the moment move to a drive, so more real memory is left for the rest. It is slow, encrypted with a new key at every start, and comes after compressed memory.">
      <div class="stack"><Meter v-if="data.memory.now" label="In use" :value="data.memory.now.used" :max="data.memory.now.size" :text="`${bytes(data.memory.now.used)} of ${bytes(data.memory.now.size)}`" />
        <p v-if="!spots.length" class="empty">There is no room for it. Connect a drive with ext4 and switch on “After every start”, or make a partition for it.</p>
        <template v-else><label class="field"><span>Place</span><select v-model="mem.place"><option value="" disabled>Choose a place</option><option v-for="s in spots" :key="s.id" :value="s.id">{{ s.name }}</option></select></label>
          <Limit v-if="spot && !spot.part" v-model="mem.size" label="Size" unit="MB" :min="data.memory.smallest_mb" :max="spot.max" :step="64" :note="`Up to ${spot.max} MB here.`" />
          <p v-if="mem.place === 'card' && !pc" class="note">Memory cards are slow and wear out from constant writing. A USB drive is the better place. On the card it can have at most 4 GB.</p></template>
        <p v-if="npu" class="small dim">The NPU and GPU of this board work in real memory only. Disk memory helps them by moving other programs out of the way.</p>
        <div class="row"><button v-if="data.memory.saved.on" class="btn end" @click="setMemory(false)">Switch off</button><button v-if="spots.length" class="btn primary" :class="{ end: !data.memory.saved.on }" :disabled="!spot" @click="setMemory(true)">{{ data.memory.saved.on ? "Save" : "Switch on" }}</button></div></div></Panel>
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
    <Modal v-if="fresh" :title="`New partition on ${fresh.d.name}`" @close="fresh = null"><form class="stack" @submit.prevent="create"><p class="dim">Uses free space only. Other partitions stay as they are.</p>
      <Limit v-model="fresh.size" label="Size" unit="MB" :min="16" :max="mb(fresh.d.gap)" :step="16" :note="`${bytes(fresh.d.gap)} are free.`" />
      <label class="field"><span>File system</span><select v-model="fresh.fs"><option value="ext4">ext4: best for this server</option><option value="exfat">exFAT: also works on Windows and macOS</option><option value="btrfs">btrfs: checksums and snapshots</option></select></label>
      <label class="field"><span>Name</span><input v-model="fresh.label" required maxlength="11" pattern="[A-Za-z0-9_\-]+" /></label><button class="btn primary">Create</button></form></Modal>
    <Modal v-if="moving" title="Move" @close="moving = null"><form class="stack" @submit.prevent="move"><label class="field"><span>New place</span><select v-model="moving.to"><option v-if="data.places[moving.what]" value="">System drive</option><option v-for="h in homes.filter((h) => h.uuid !== data.places[moving.what])" :key="h.name" :value="h.name">{{ h.label || h.name }} ({{ bytes(h.space?.available) }} free)</option></select></label>
      <p class="note">{{ moving.what === "media" ? "Apps that use the library stop until it is done, and the dashboard restarts at the end." : "The app stops until it is done." }} The drive then has to stay connected.</p><button class="btn primary">Move</button></form></Modal>
    <Modal v-if="edit" title="Shared folders" wide @close="edit = null"><form class="stack" @submit.prevent="save">
      <fieldset v-for="(s, i) in edit.shares" :key="i" class="panel stack"><div class="grid" style="--min: 13rem"><label class="field"><span>Name</span><input v-model="s.name" required /></label><label class="field"><span>Folder</span><input v-model="s.path" class="mono" required placeholder="/data/media/Shared" /></label><label class="field"><span>NFS clients, such as 192.168.1.0/24</span><input v-model="s.nfs" class="mono" placeholder="off" /></label></div>
        <div class="row"><label class="check"><input v-model="s.smb" type="checkbox" /> SMB</label><label class="check"><input v-model="s.writable" type="checkbox" /> Allow changes</label><button type="button" class="btn danger end" @click="edit.shares.splice(i, 1)">Stop sharing</button></div></fieldset>
      <button type="button" class="btn" @click="edit.shares.push({ name: '', path: '/data/media/', writable: true, smb: true, nfs: '' })">Add a folder</button>
      <label class="field"><span>New SMB password (user name: admin)</span><input v-model="edit.password" type="password" autocomplete="new-password" placeholder="keep the current one" /></label>
      <div class="row"><button class="btn primary end">Save</button></div></form></Modal>
  </div>
</template>
<style scoped>fieldset { margin: 0; }</style>
