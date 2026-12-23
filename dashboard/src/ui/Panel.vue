<script setup>defineProps({ title: String, note: String });</script>
<template>
  <section class="panel">
    <header v-if="title || $slots.actions"><h2>{{ title }}</h2><div v-if="$slots.actions" class="row end"><slot name="actions" /></div><p v-if="note">{{ note }}</p></header>
    <slot />
  </section>
</template>
