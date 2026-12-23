<script setup>
import { computed, onUnmounted, reactive, ref } from "vue";
import { useLoad } from "../lib/store.js";
import { act, del, post } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { enc } from "../lib/format.js";
const { data: apps } = useLoad("apps", 15), { data: cams, load } = useLoad("cameras", 20);
const list = computed(() => ["homeassistant", "mosquitto", "node-red"].map((i) => apps.value?.find((a) => a.id === i)).filter(Boolean));
const f = reactive({ name: "", source: "" }), live = ref(null), tick = ref(Date.now());
const timer = setInterval(() => document.visibilityState === "visible" && !live.value && (tick.value = Date.now()), 10000);
onUnmounted(() => clearInterval(timer));
async function add() { if (await act(() => post("cameras", { ...f }), "Camera added")) { f.name = f.source = ""; load(); } }
async function drop(n) { if (await ask({ title: `Remove camera ${n}?`, ok: "Remove" })) { await act(() => del("cameras/" + enc(n))); load(); } }
const host = location.hostname;
const word = { running: "good", starting: "warn", failed: "bad" };
</script>
<template>
  <div class="page"><h1>Home automation</h1>
    <div class="grid even"><Panel v-for="a in list" :key="a.id" :title="a.name" :note="a.summary"><div class="row"><span class="pill" :class="word[a.state]">{{ a.installed ? a.state : "not installed" }}</span><RouterLink class="btn end" :to="'/apps/' + a.id">Details</RouterLink><a v-if="a.port && a.state === 'running'" class="btn" :href="`http://${host}:${a.port}`" target="_blank" rel="noopener">Open</a></div></Panel></div>
    <Panel title="Cameras" note="Network cameras through RTSP, ONVIF or HTTP. Pictures pass through this server and need a login."><p v-if="cams && !cams.installed" class="note">Install <RouterLink to="/apps/go2rtc">Cameras</RouterLink> first.</p>
      <template v-else><p v-if="cams && !cams.cameras.length" class="empty">No cameras yet.</p><div class="grid"><figure v-for="c in cams?.cameras" :key="c.name"><button class="shot" :aria-label="`Watch ${c.name} live`" @click="live = c.name"><img :src="`/api/cameras/${enc(c.name)}/still.jpg?t=${tick}`" :alt="`Latest picture from ${c.name}`" loading="lazy" /></button><figcaption class="row"><strong class="grow">{{ c.name }}</strong><button class="btn danger" @click="drop(c.name)">Remove</button></figcaption></figure></div>
        <form class="cam" @submit.prevent="add"><label class="field"><span>Name</span><input v-model="f.name" required pattern="[A-Za-z0-9_\-]+" /></label><label class="field grow"><span>Address</span><input v-model="f.source" class="mono" placeholder="rtsp://user:password@192.168.1.20/stream1" required autocomplete="off" /></label><button class="btn primary" style="align-self: end">Add</button></form></template></Panel>
    <Modal v-if="live" :title="live" wide @close="live = null"><video :src="`/api/cameras/${enc(live)}/live.mp4`" autoplay muted playsinline controls /><p class="small dim">If nothing plays, the camera probably sends H.265. Set it to H.264, which every browser can show.</p></Modal>
  </div>
</template>
<style scoped>.cam { display: grid; grid-template-columns: minmax(0, 12rem) minmax(0, 1fr) auto; gap: 0.8rem; margin-top: 1.1rem; } @media (max-width: 700px) { .cam { grid-template-columns: minmax(0, 1fr); } } figure { margin: 0; display: grid; gap: 0.5rem; } .shot { padding: 0; border: 1px solid var(--border); border-radius: 9px; overflow: hidden; background: var(--muted); aspect-ratio: 16/9; cursor: pointer; } img, video { width: 100%; height: 100%; object-fit: contain; display: block; } video { max-height: 70vh; }</style>
