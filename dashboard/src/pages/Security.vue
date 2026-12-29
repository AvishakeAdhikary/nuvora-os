<script setup>
import { ref, watch } from "vue";
import { useLoad } from "../lib/store.js";
import { act, post } from "../lib/api.js";
import { ask } from "../lib/ask.js";
const { data: set, load: ls } = useLoad("settings"), keys = ref("");
watch(set, (s) => s && (keys.value = s.ssh_keys.join("\n")));
async function plain(e) { await act(() => post("settings", { plain_programs: e.target.checked }), "Saved"); ls(); }
async function saveKeys() { const list = keys.value.split("\n").map((x) => x.trim()).filter(Boolean); if (!list.length && !(await ask({ title: "Remove all SSH keys?", text: "Nobody will be able to sign in over SSH.", ok: "Remove them" }))) return; await act(() => post("settings", { ssh_keys: list }), "SSH keys saved"); ls(); }
const { data: vault } = useLoad("vault"), rec = ref(""), reckey = ref("");
async function showKey() { const r = await act(() => post("vault/key")); if (r) reckey.value = r.key; }
async function recover() { if (await act(() => post("vault/recover", { key: rec.value }), "Unlocked. The apps are starting")) { rec.value = ""; setTimeout(() => location.reload(), 4000); } }
</script>
<template>
  <div class="page"><h1>Security</h1>
    <Panel v-if="set" title="Encrypted connection" note="The dashboard has its own certificate. Each device needs it once, and then trusts this server."><div class="stack"><p class="small dim">Fingerprint (SHA-256): <code class="break" translate="no">{{ set.https.fingerprint }}</code></p><div class="row"><a class="btn" href="/nuvora-ca.crt" download="nuvora-ca.crt">Download the certificate</a></div>
      <label class="check"><input type="checkbox" :checked="set.https.plain_programs" @change="plain" /><span>Programs with a token may connect without encryption</span></label><p class="small dim">Only for programs that cannot be told to trust the certificate. Anyone on the network can then read the token.</p></div></Panel>
    <Panel title="SSH keys" note="Public keys that may sign in as admin, one per line. SSH never accepts passwords."><form class="stack" @submit.prevent="saveKeys"><textarea v-model="keys" class="mono" spellcheck="false" aria-label="SSH public keys" placeholder="ssh-ed25519 AAAA…" /><button class="btn primary" style="justify-self: end">Save</button></form></Panel>
    <Panel v-if="vault" title="Stored passwords" note="Passwords and tokens of apps and services are stored encrypted, and only this machine can read them."><template v-if="vault.locked"><p class="note">This drive was used in another machine. Enter its recovery key to read the stored passwords again.</p><form class="row" @submit.prevent="recover"><input v-model="rec" class="mono grow" required autocomplete="off" aria-label="Recovery key" /><button class="btn primary">Unlock</button></form></template>
      <template v-else><p v-if="!vault.bound" class="note">This machine has no serial number, so the drive alone is enough to read them.</p><p class="small dim">Keep the recovery key somewhere else, for example on paper. You need it if this machine breaks and you put the drive in another one. Backups hold passwords in plain text, so protect the drive you keep them on.</p><button class="btn" style="margin-top: 0.8rem" @click="showKey">Show the recovery key</button></template></Panel>
    <Modal v-if="reckey" title="Recovery key" @close="reckey = ''"><pre class="out">{{ reckey }}</pre></Modal></div>
</template>
