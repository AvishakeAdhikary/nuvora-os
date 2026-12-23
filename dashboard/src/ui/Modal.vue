<script setup>
import { ref, onMounted } from "vue";
defineProps({ title: String, wide: Boolean });
const emit = defineEmits(["close"]), el = ref();
onMounted(() => el.value.showModal());
</script>
<template>
  <dialog ref="el" :class="{ wide }" :aria-label="title" @close="emit('close')" @click.self="el.close()">
    <div class="stack"><div class="row"><h2 class="grow">{{ title }}</h2><button class="btn ghost icon" aria-label="Close" @click="el.close()"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18" /></svg></button></div><slot :close="() => el.close()" /></div>
  </dialog>
</template>
