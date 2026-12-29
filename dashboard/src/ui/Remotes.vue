<script setup>
// Folders on other computers: Windows and NAS shares (SMB), NFS and SFTP.
import { computed, ref } from "vue";
import { useLoad } from "../lib/store.js";
import { act, del, post, put } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { bytes, enc } from "../lib/format.js";
const { data: list, load } = useLoad("storage/remote", 10);
const kinds = { smb: "SMB: Windows and most NAS", nfs: "NFS: Linux and NAS", sftp: "SFTP: any computer with SSH" };
const places = { smb: "Films/New", nfs: "/volume1/films", sftp: "/home/me/films" }, ports = { smb: 445, nfs: 2049, sftp: 22 };
const f = ref(null), seen = ref(null), busy = ref(false);
const empty = { dir: "", kind: "smb", host: "", port: 0, folder: "", user: "", domain: "", host_key: "", read_only: false, encrypt: true, library: false };
// A server with another identity has to be confirmed again before anything is sent to it.
function open(r, other) { seen.value = null; f.value = { ...empty, ...r, isNew: !r, password: "", more: !!(r?.port || r?.domain) }; if (other) f.value.host_key = ""; }
const known = computed(() => f.value.kind !== "sftp" || !!f.value.host_key);
function changed() { f.value.host_key = ""; seen.value = null; }
async function look() { busy.value = true; seen.value = await act(() => post("storage/remote-identity", { host: f.value.host, port: +f.value.port || 0 })); busy.value = false; }
async function save() {
  if (!known.value && !seen.value) return look();
  const { isNew, password, more, ...r } = f.value;
  if (seen.value) r.host_key = seen.value.host_key;
  busy.value = true;
  // Nothing typed for a drive that exists means: keep the saved password.
  const done = await act(() => put("storage/remote", { remote: { ...r, port: +r.port || 0 }, password: password || (isNew ? "" : null) }), "Connected");
  busy.value = false;
  if (done) { f.value = null; load(); }
}
async function remove(r) {
  if (await ask({ title: `Disconnect ${r.dir}?`, text: "The files stay on the other computer. Only the connection and its password are deleted here.", ok: "Disconnect" })) { await act(() => del("storage/remote/" + enc(r.dir)), "Disconnected"); load(); }
}
</script>
<template>
  <Panel title="Remote drives" note="Folders on other computers and NAS devices. They connect by themselves after every start, and come back when the other computer does."><template #actions><button class="btn" @click="open()">Add a remote drive</button></template>
    <p v-if="list && !list.length" class="empty">No remote drives yet.</p>
    <ul class="list"><li v-for="{ remote: r, state: s } in list" :key="r.dir"><div class="grow" style="min-width: 12rem"><strong class="mono" translate="no">{{ r.dir }}</strong><div class="small dim break" translate="no">{{ r.kind.toUpperCase() }} · {{ r.host }} · {{ r.folder || "~" }}</div><p v-if="s?.error" class="small note">{{ s.error }}</p></div>
      <div v-if="s?.space?.total" style="flex: 1 1 12rem"><Meter label="Used" :value="s.space.total - s.space.available" :max="s.space.total" :text="`${bytes(s.space.total - s.space.available)} of ${bytes(s.space.total)}`" /></div>
      <span v-if="r.library" class="pill plain">in the media library</span><span v-if="r.read_only" class="pill plain">read only</span><span class="pill" :class="s?.on ? 'good' : 'warn'">{{ s?.on ? "connected" : s?.error ? "not connected" : "connecting" }}</span>
      <button class="btn" @click="open(r, s?.error?.includes('another identity'))">Edit</button><button class="btn danger" @click="remove(r)">Disconnect</button></li></ul>
    <Modal v-if="f" :title="f.isNew ? 'Add a remote drive' : 'Edit the remote drive'" wide @close="f = null"><form class="stack" @submit.prevent="save"><div class="grid" style="--min: 14rem">
        <label class="field"><span>Kind</span><select v-model="f.kind" @change="changed"><option v-for="(n, k) in kinds" :key="k" :value="k">{{ n }}</option></select></label>
        <label class="field"><span>Name here</span><input v-model="f.dir" required maxlength="40" pattern="[A-Za-z0-9_][A-Za-z0-9_\-]*" :disabled="!f.isNew" placeholder="films" /></label>
        <label class="field"><span>Server</span><input v-model.trim="f.host" class="mono" required placeholder="nas.local" @input="changed" /></label>
        <label class="field"><span>{{ f.kind === "smb" ? "Share, and a folder in it if you like" : "Folder" }}</span><input v-model="f.folder" class="mono" :required="f.kind !== 'sftp'" :placeholder="places[f.kind]" /></label>
        <template v-if="f.kind !== 'nfs'"><label class="field"><span>User name</span><input v-model="f.user" autocomplete="off" :required="f.kind === 'sftp'" /><small v-if="f.kind === 'smb'">Empty means as a guest.</small></label>
          <label class="field"><span>Password</span><input v-model="f.password" type="password" autocomplete="new-password" :placeholder="f.isNew ? '' : 'keep the current one'" /><small v-if="f.kind === 'sftp'">Empty means with the key of this server, which you see in the next step.</small></label></template></div>
      <p v-if="f.kind === 'nfs'" class="note">NFS has no password and is not encrypted. The other computer decides by address who may use the folder. Use it only in your own network.</p>
      <div class="row"><label v-if="f.kind === 'smb' && f.user" class="check"><input v-model="f.encrypt" type="checkbox" /> Only encrypted</label><label class="check"><input v-model="f.read_only" type="checkbox" /> Read only</label><label class="check"><input v-model="f.library" type="checkbox" /> Show in the media library</label></div>
      <p v-if="f.library" class="small dim">Apps such as Jellyfin then find it as a folder with this name. While the other computer is off, the folder is empty, and an app may take its files for deleted.</p>
      <details :open="f.more"><summary class="small dim">More</summary><div class="grid" style="--min: 14rem; margin-top: 0.8rem"><label class="field"><span>Port</span><input v-model="f.port" type="number" min="0" max="65535" @input="changed" /><small>0 is the usual one, {{ ports[f.kind] }}.</small></label><label v-if="f.kind === 'smb'" class="field"><span>Domain</span><input v-model="f.domain" /></label></div></details>
      <div v-if="seen" class="panel stack tight"><strong>Is this your server?</strong><p class="small">Its fingerprint is <code class="break" translate="no">{{ seen.fingerprint }}</code>. Compare it on the server itself with: <code class="break" translate="no">ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub</code></p>
        <p v-if="!f.password" class="small">Without a password, add this line to the file <code translate="no">~/.ssh/authorized_keys</code> on the server first: <code class="break" translate="no">{{ seen.own_key }}</code></p></div>
      <p class="small dim">Data of apps cannot live here, because databases break when a network stops. Use a connected drive for that.</p>
      <button class="btn primary end" :disabled="busy">{{ busy ? "Connecting…" : known || seen ? (seen ? "Yes, connect" : "Connect") : "Continue" }}</button></form></Modal></Panel>
</template>
<style scoped>summary { cursor: pointer; }</style>
