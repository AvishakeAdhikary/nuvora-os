<script setup>
// The page of an app sends people here to sign in. Afterwards it opens. The address comes from the
// list of apps, never from the link, so that nobody can be sent to another place.
import { ref } from "vue";
import { useRoute } from "vue-router";
import { get } from "../lib/api.js";
import { appLink } from "../lib/store.js";
const id = useRoute().params.id, a = ref(), error = ref("");
get("apps").then((l) => { a.value = l.find((x) => x.id === id) || null; const to = appLink(a.value); if (to) location.replace(to); }).catch((e) => (error.value = e.message));
</script>
<template>
  <div class="page"><h1>{{ a?.name || "Application" }}</h1>
    <p v-if="error" class="note">{{ error }}</p><p v-else-if="a === undefined" class="empty">Loading…</p>
    <p v-else-if="appLink(a)" class="dim">Opening…</p><template v-else><p class="note">Your account cannot open this app. An owner can change that on the Users page.</p><p><RouterLink class="btn" to="/">Go to the overview</RouterLink></p></template></div>
</template>
