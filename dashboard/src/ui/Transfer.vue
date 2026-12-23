<script setup>
import { ref } from "vue";
import { bytes } from "../lib/format.js";
const p = defineProps({ s: Object }), text = ref("");
function say() { if (text.value) { p.s.text(text.value); text.value = ""; } }
</script>
<template>
  <p v-if="s.error" class="note" role="alert">{{ s.error }}</p>
  <template v-if="s.state === 'open'"><p class="pill good">Connected</p><label class="field"><span>Send files</span><input type="file" multiple @change="[...$event.target.files].forEach(s.send); $event.target.value = ''" /></label><form class="row" @submit.prevent="say"><input v-model="text" class="grow" placeholder="Or send a piece of text" aria-label="Text to send" /><button class="btn">Send</button></form></template>
  <ul class="list"><li v-for="(i, n) in s.items" :key="s.items.length - n"><span class="pill plain">{{ i.dir === "in" ? "received" : "sent" }}</span><pre v-if="i.text != null" class="grow">{{ i.text }}</pre><template v-else><span class="grow break">{{ i.name }}</span><span class="small dim num">{{ i.got < i.size ? `${bytes(i.got)} of ` : "" }}{{ bytes(i.size) }}</span><a v-if="i.url" class="btn" :href="i.url" :download="i.name">Save</a></template></li></ul>
</template>
