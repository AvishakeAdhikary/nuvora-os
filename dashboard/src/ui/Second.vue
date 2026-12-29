<script setup>
// The second step for signing in: passkeys, codes from an app, and backup codes.
import { ref } from "vue";
import { act, post, del } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { ago, when } from "../lib/format.js";
import { possible, create } from "../lib/passkey.js";
const props = defineProps({ second: Object }), emit = defineEmits(["change"]);
const app = ref(null), code = ref(""), codes = ref(null);
const device = () => ({ iPhone: "iPhone", iPad: "iPad", Android: "Android", Windows: "Windows", Macintosh: "Mac", Linux: "Linux" })[/iPhone|iPad|Android|Windows|Macintosh|Linux/.exec(navigator.userAgent)?.[0]] || "Passkey";
async function add() { if ((await act(() => create(device()))) === true) emit("change"); }
async function start() { app.value = await act(() => post("second/start")) || null; code.value = ""; }
async function finish() {
  try { codes.value = (await post("second", { id: app.value.id, code: code.value.replace(/\s/g, "") })).codes; app.value = null; }
  catch (e) { if (e.more?.id) app.value.id = e.more.id; else app.value = null; code.value = ""; act(() => { throw e; }); }
}
async function fresh() { const r = await act(() => post("second/codes")); if (r) codes.value = r.codes; }
async function drop(path, title, text) { if (await ask({ title, text, ok: "Remove" })) { await act(() => del(path), "Removed"); emit("change"); } }
function done() { codes.value = null; emit("change"); }
const save = () => URL.createObjectURL(new Blob([codes.value.join("\n") + "\n"], { type: "text/plain" }));
</script>
<template>
  <div class="stack">
    <ul v-if="second.passkeys.length || second.code" class="list">
      <li v-for="k in second.passkeys" :key="k.id"><div class="grow"><strong translate="no">{{ k.name }}</strong> <span class="pill plain">passkey</span><p class="small dim">for <span translate="no">{{ k.host }}</span>, used {{ ago(k.seen) }}</p></div><button class="btn danger" @click="drop('passkeys/' + k.id, 'Remove this passkey?', 'It no longer signs you in. Delete it on the device as well.')">Remove</button></li>
      <li v-if="second.code"><div class="grow"><strong>Codes from an app</strong><p class="small dim">{{ second.backup }} backup codes left</p></div><button class="btn" @click="fresh">New backup codes</button><button class="btn danger" @click="drop('second', 'Switch the codes off?', 'Then your password alone is enough to sign in.')">Switch off</button></li>
    </ul>
    <div class="row"><button v-if="possible()" class="btn primary" @click="add">Add a passkey</button><button v-if="!second.code" class="btn" @click="start">Use codes from an app</button></div>
    <p v-if="!possible()" class="small dim">Browsers allow passkeys only over HTTPS with a name, such as nuvora.local, and not with a numeric address.</p>
    <Modal v-if="app" title="Codes from an app" @close="app = null"><form class="stack" @submit.prevent="finish">
      <p class="dim">Scan this with an authenticator app, then enter the code that it shows.</p>
      <div class="qr" role="img" aria-label="QR code" v-html="app.qr" />
      <p class="small dim">Or type this into the app: <code class="break" translate="no">{{ app.secret.match(/.{4}/g).join(" ") }}</code></p>
      <label class="field"><span>Code</span><input v-model="code" class="mono" inputmode="numeric" autocomplete="one-time-code" required pattern="[0-9 ]{6,7}" autofocus /></label>
      <button class="btn primary">Switch on</button></form></Modal>
    <Modal v-if="codes" title="Your backup codes" @close="done"><p class="dim">Each code signs you in once if your phone is lost. Keep them somewhere safe. They are not shown again.</p><pre class="out" translate="no">{{ codes.join("\n") }}</pre>
      <div class="row"><a class="btn" :href="save()" download="nuvora-backup-codes.txt">Save as a file</a><button class="btn primary end" @click="done">I have saved them</button></div></Modal>
  </div>
</template>
<style scoped>.qr { background: #fff; border-radius: 9px; padding: 0.6rem; width: fit-content; margin: 0 auto; } .qr :deep(svg) { display: block; width: 13rem; height: 13rem; }</style>
