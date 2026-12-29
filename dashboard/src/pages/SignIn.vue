<script setup>
import { reactive, ref } from "vue";
import { post } from "../lib/api.js";
import { state } from "../lib/store.js";
const emit = defineEmits(["done"]);
const f = reactive({ code: "", name: "", password: "", again: "" }), error = ref(""), busy = ref(false);
async function send() {
  error.value = "";
  if (state.me.setup && f.password !== f.again) { error.value = "The two passwords are different."; return; }
  busy.value = true;
  try {
    await (state.me.setup ? post("setup", { code: f.code.trim(), name: f.name, password: f.password }) : post("login", { name: f.name, password: f.password }));
    emit("done");
  } catch (e) { error.value = e.message; } finally { busy.value = false; }
}
</script>
<template>
  <main>
    <form class="panel stack" @submit.prevent="send">
      <div class="stack tight"><Mark class="mark" /><h1>{{ state.me.hostname || "nuvora" }}</h1>
        <p class="dim">{{ state.me.setup ? "Create the owner account for this server." : "Sign in to this server." }}</p></div>
      <label v-if="state.me.setup" class="field"><span>Setup code</span><input v-model="f.code" class="mono" required autocomplete="one-time-code" spellcheck="false" />
        <small>It is in setup-code.txt on the card's NUVORA drive. Over SSH: sudo cat /data/nuvora/state/setup-code</small></label>
      <label class="field"><span>User name</span><input v-model="f.name" required autocomplete="username" autocapitalize="off" spellcheck="false" /></label>
      <label class="field"><span>Password</span><input v-model="f.password" type="password" required :minlength="state.me.setup ? 10 : 1" :autocomplete="state.me.setup ? 'new-password' : 'current-password'" />
        <small v-if="state.me.setup">At least 10 characters.</small></label>
      <label v-if="state.me.setup" class="field"><span>Password again</span><input v-model="f.again" type="password" required autocomplete="new-password" /></label>
      <p v-if="error" role="alert" class="pill bad">{{ error }}</p>
      <button class="btn primary" :disabled="busy">{{ state.me.setup ? "Create account" : "Sign in" }}</button>
    </form>
  </main>
</template>
<style scoped>main { min-height: 100dvh; display: grid; place-items: center; padding: 1rem; } form { width: min(24rem, 100%); } .mark { width: 3.6rem; margin-bottom: 0.4rem; } .pill { white-space: normal; line-height: 1.4; }</style>
