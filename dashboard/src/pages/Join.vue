<script setup>
import { onUnmounted } from "vue";
import { useRoute } from "vue-router";
import { room } from "../lib/rtc.js";
import Transfer from "../ui/Transfer.vue";
const s = room(useRoute().params.code, false);
onUnmounted(() => s.close());
</script>
<template><main><section class="panel stack"><h1>Direct share</h1><p class="dim">Files go straight between the two browsers. Keep this page open until they have arrived.</p><p v-if="s.state === 'waiting'" role="status">Connecting…</p><Transfer :s="s" /></section></main></template>
<style scoped>main { min-height: 100dvh; display: grid; place-items: center; padding: 1rem; } section { width: min(34rem, 100%); }</style>
