<script setup>
import { ref, watch } from "vue";
import { doubt } from "../lib/sure.js";
import { post } from "../lib/api.js";
import { possible, show } from "../lib/passkey.js";
const pw = ref(""), error = ref(""), busy = ref(false);
watch(doubt, () => { pw.value = error.value = ""; });
async function run(f) {
  error.value = ""; busy.value = true;
  try { if ((await f()) !== false) doubt.value?.(true); } catch (e) { error.value = e.message; } finally { busy.value = false; }
}
</script>
<template>
  <Modal v-if="doubt" title="Is it still you?" @close="doubt?.(false)"><form class="stack" @submit.prevent="run(() => post('confirm', { password: pw }))">
    <p class="dim">Your last check was more than 15 minutes ago. Confirm it before something important changes.</p>
    <label class="field"><span>Your password</span><input v-model="pw" type="password" required autocomplete="current-password" autofocus /></label>
    <p v-if="error" role="alert" class="pill bad" style="white-space: normal">{{ error }}</p>
    <div class="row"><button v-if="possible()" type="button" class="btn" :disabled="busy" @click="run(() => show('confirm/start', 'confirm/passkey'))">Use a passkey</button><button class="btn primary end" :disabled="busy">Confirm</button></div>
  </form></Modal>
</template>
