<script setup>
import { computed, reactive, ref, watch } from "vue";
import { act, get, post } from "../lib/api.js";
import { possible, show } from "../lib/passkey.js";
import Second from "../ui/Second.vue";
import { state } from "../lib/store.js";
const emit = defineEmits(["done"]);
const change = computed(() => !!state.me.must_change);
const f = reactive({ code: "", old: "", name: "", password: "", again: "" }), error = ref(""), busy = ref(false);
const ticket = ref(""), digits = ref(""), second = ref(null);
const must = computed(() => !!state.me.user && !change.value && state.me.must_second);
async function look() { second.value = (await get("mine").catch(() => null))?.second; if (second.value?.passkeys.length || second.value?.code) emit("done"); }
watch(must, (m) => m && look(), { immediate: true });
async function run(f) { error.value = ""; busy.value = true; try { await f(); } catch (e) { error.value = e.message; } finally { busy.value = false; } }
const passkey = () => run(async () => { if (await show("login/passkey-start", "login/passkey")) emit("done"); });
const sendCode = () => run(async () => {
  try { await post("login/code", { id: ticket.value, code: digits.value }); ticket.value = ""; emit("done"); }
  catch (e) { digits.value = ""; ticket.value = e.more?.code || (e.status === 429 ? ticket.value : ""); throw e; }
});
async function leave() { await act(() => post("logout")); emit("done"); }
async function send() {
  error.value = "";
  if ((state.me.setup || change.value) && f.password !== f.again) { error.value = "The two passwords are different."; return; }
  busy.value = true;
  try {
    if (change.value) { await post("password", { current: f.old, new: f.password }); Object.assign(f, { old: "", password: "", again: "" }); }
    else {
      const r = await (state.me.setup ? post("setup", { code: f.code.trim(), name: f.name, password: f.password }) : post("login", { name: f.name, password: f.password }));
      f.password = "";
      if (r.code) { ticket.value = r.code; return; }
    }
    emit("done");
  } catch (e) { error.value = e.message; } finally { busy.value = false; }
}
</script>
<template>
  <main>
    <section v-if="must" class="panel stack"><div class="stack tight"><Mark class="mark" /><h1>One more step</h1><p class="dim">Your group asks for more than a password. Choose how you want to prove that it is you.</p></div>
      <Second v-if="second" :second="second" @change="look" /><button class="btn" @click="leave">Sign out</button></section>
    <form v-else-if="ticket" class="panel stack" @submit.prevent="sendCode"><div class="stack tight"><Mark class="mark" /><h1>Enter your code</h1><p class="dim">From your authenticator app, or one of your backup codes.</p></div>
      <label class="field"><span>Code</span><input v-model="digits" class="mono" required maxlength="20" autocomplete="one-time-code" autocapitalize="off" spellcheck="false" autofocus /></label>
      <p v-if="error" role="alert" class="pill bad">{{ error }}</p>
      <button class="btn primary" :disabled="busy">Sign in</button><button type="button" class="btn" @click="ticket = error = ''">Back</button></form>
    <form v-else class="panel stack" @submit.prevent="send">
      <div class="stack tight"><Mark class="mark" /><h1>{{ state.me.hostname || "nuvora" }}</h1>
        <p class="dim">{{ change ? "Somebody else set your password. Choose one that only you know." : state.me.setup ? "Create the owner account for this server." : "Sign in to this server." }}</p></div>
      <label v-if="state.me.setup" class="field"><span>Setup code</span><input v-model="f.code" class="mono" required autocomplete="one-time-code" spellcheck="false" />
        <small>It is in setup-code.txt on the card's NUVORA drive. Over SSH: sudo cat /data/nuvora/state/setup-code</small></label>
      <label v-if="change" class="field"><span>The password you just used</span><input v-model="f.old" type="password" required autocomplete="current-password" /></label>
      <label v-else class="field"><span>User name</span><input v-model="f.name" required autocomplete="username" autocapitalize="off" spellcheck="false" /></label>
      <label class="field"><span>{{ change ? "New password" : "Password" }}</span><input v-model="f.password" type="password" required :minlength="state.me.setup || change ? 10 : 1" :autocomplete="state.me.setup || change ? 'new-password' : 'current-password'" />
        <small v-if="state.me.setup || change">At least 10 characters.</small></label>
      <label v-if="state.me.setup || change" class="field"><span>Password again</span><input v-model="f.again" type="password" required autocomplete="new-password" /></label>
      <p v-if="error" role="alert" class="pill bad">{{ error }}</p>
      <button class="btn primary" :disabled="busy">{{ change ? "Save" : state.me.setup ? "Create account" : "Sign in" }}</button>
      <button v-if="!change && !state.me.setup && possible()" type="button" class="btn" :disabled="busy" @click="passkey">Sign in with a passkey</button>
    </form>
  </main>
</template>
<style scoped>main { min-height: 100dvh; display: grid; place-items: center; padding: 1rem; } form, section { width: min(24rem, 100%); } .mark { width: 3.6rem; margin-bottom: 0.4rem; } .pill { white-space: normal; line-height: 1.4; }</style>
