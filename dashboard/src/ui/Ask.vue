<script setup>
// Confirmation used before anything that cannot be undone. `word` must be typed exactly.
import { ref } from "vue";
import Modal from "./Modal.vue";
import { asking, answer } from "../lib/ask.js";
const typed = ref(""), chosen = ref("");
function done(v) { answer(v); typed.value = chosen.value = ""; }
</script>
<template>
  <Modal v-if="asking" :title="asking.title" @close="done(null)">
    <form class="stack" @submit.prevent="done(chosen || typed || true)">
      <p class="dim">{{ asking.text }}</p>
      <label v-if="asking.word || asking.input" class="field"><span>{{ asking.input || `Type "${asking.word}" to continue` }}</span>
        <input v-model="typed" :type="asking.type || 'text'" autocomplete="off" autocapitalize="off" spellcheck="false" autofocus /></label>
      <fieldset v-if="asking.choices" class="plain"><label v-for="(n, k) in asking.choices" :key="k" class="check"><input v-model="chosen" type="radio" name="choice" :value="k" required />{{ n }}</label></fieldset>
      <div class="row"><button class="btn end" type="button" @click="done(null)">Cancel</button>
        <button class="btn" :class="asking.word ? 'danger' : 'primary'" :disabled="asking.word ? typed !== asking.word : asking.input && !typed">{{ asking.ok || "Continue" }}</button></div>
    </form>
  </Modal>
</template>
