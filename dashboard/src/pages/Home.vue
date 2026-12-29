<script setup>
import { computed, onUnmounted, reactive, ref } from "vue";
import { useLoad } from "../lib/store.js";
import { act, del, post, put } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { enc } from "../lib/format.js";
import Wake from "../ui/Wake.vue";
const { data: apps } = useLoad("apps", 15), { data: cams, load } = useLoad("cameras", 20);
const { data: w, load: loadWatch } = useLoad("camera-watch", 20), rule = ref(null);
const kinds = ["person", "cat", "dog", "bird", "bicycle", "car", "motorcycle", "bus", "truck"];
const setRule = (n) => (rule.value = { name: n, on: true, labels: ["person"], speak: false, keep_days: 14, ...(w.value?.watch[n] || {}) });
async function saveRule() { const { name, ...r } = rule.value; if (await act(() => put("camera-watch/" + enc(name), r), "Saved")) { rule.value = null; loadWatch(); } }
const media = (e, x) => `/api/files/content?path=${enc(`library/Cameras/${e.camera}/${e.name}.${x}`)}`;
const { data: ha } = useLoad("homeassistant", 30), say = ref("");
async function speak() { if (await act(() => post("voice/announce", { text: say.value }))) say.value = ""; }
const list = computed(() => ["homeassistant", "voice", "mosquitto", "node-red"].map((i) => apps.value?.find((a) => a.id === i)).filter(Boolean));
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
    <Panel v-if="ha?.homeassistant" title="Home Assistant" note="Its apps, updates and backups are in its own settings, under Apps."><p v-if="ha.error" class="note">{{ ha.error }}</p>
      <template v-if="ha.status"><div class="row"><span class="pill" :class="ha.status.healthy ? 'good' : 'bad'">{{ ha.status.healthy ? "healthy" : "needs attention" }}</span><span class="small dim">Supervisor {{ ha.status.supervisor }}</span></div><p v-if="ha.status.unhealthy.length" class="note">Reported by Home Assistant: {{ ha.status.unhealthy.join(", ") }}</p>
        <ul v-if="ha.status.apps.length" class="small"><li v-for="a in ha.status.apps" :key="a.slug">{{ a.name }} {{ a.version }}: {{ a.state }}</li></ul><p v-else class="small dim">No Home Assistant apps are installed.</p></template></Panel>
    <Panel v-if="ha?.homeassistant && ha.voice" title="Voice assistant" note="Say the wake word, wait for the sound, then speak."><template #actions><RouterLink class="btn" to="/sound">Speakers and microphones</RouterLink><button class="btn" @click="act(() => post('voice/link'))">Connect again</button></template><form class="row" @submit.prevent="speak"><input v-model="say" class="grow" maxlength="1000" required aria-label="Text to speak" placeholder="Dinner is ready" /><button class="btn primary">Say it</button></form></Panel>
    <Wake />
    <Panel title="Cameras" note="Network cameras through RTSP, ONVIF or HTTP, and USB cameras. Pictures pass through this server and need a login."><p v-if="cams && !cams.installed" class="note">Install <RouterLink to="/apps/go2rtc">Cameras</RouterLink> first.</p>
      <template v-else><p v-if="cams && !cams.cameras.length" class="empty">No cameras yet.</p><div class="grid"><figure v-for="c in cams?.cameras" :key="c.name"><button class="shot" :aria-label="`Watch ${c.name} live`" @click="live = c"><img :src="`/api/cameras/${enc(c.name)}/still.jpg?t=${tick}`" :alt="`Latest picture from ${c.name}`" loading="lazy" /></button><figcaption class="row"><strong class="grow">{{ c.name }}</strong><button class="btn" @click="setRule(c.name)">{{ w?.watch[c.name]?.on ? "Watching" : "Watch" }}</button><button class="btn danger" @click="drop(c.name)">Remove</button></figcaption></figure></div>
        <p v-for="u in cams?.usb" :key="u.source" class="row small"><span class="grow">USB camera found: {{ u.name }}</span><button class="btn" @click="f.source = u.source; f.name ||= 'webcam'">Use it</button></p>
        <form class="cam" @submit.prevent="add"><label class="field"><span>Name</span><input v-model="f.name" required pattern="[A-Za-z0-9_\-]+" /></label><label class="field grow"><span>Address</span><input v-model="f.source" class="mono" placeholder="rtsp://user:password@192.168.1.20/stream1" required autocomplete="off" /></label><button class="btn primary" style="align-self: end">Add</button></form></template></Panel>
    <Panel v-if="w?.events.length" title="Seen by the cameras" note="Pictures and films are in the library, under Cameras."><div class="grid"><figure v-for="e in w.events.slice(0, 12)" :key="e.camera + e.name"><a class="shot" :href="media(e, e.film ? 'mp4' : 'jpg')" target="_blank" rel="noopener"><img :src="media(e, 'jpg')" :alt="`${e.camera}: ${e.name}`" loading="lazy" /></a><figcaption class="small">{{ e.camera }}<br /><span class="dim">{{ e.name }}</span></figcaption></figure></div></Panel>
    <Modal v-if="rule" :title="`Watch ${rule.name}`" @close="rule = null"><form class="stack" @submit.prevent="saveRule"><p v-if="!w?.ready" class="note">Install <RouterLink to="/apps/npu-vision">Object detection</RouterLink> first.</p><label class="check"><input v-model="rule.on" type="checkbox" /> Look for new objects every few seconds</label><p class="small dim">When something new appears, a picture and a 15 second film are saved and you get a message.</p>
      <fieldset class="row"><legend class="dim small">Look for (none means everything)</legend><label v-for="k in kinds" :key="k" class="check"><input v-model="rule.labels" type="checkbox" :value="k" /> {{ k }}</label></fieldset>
      <label class="check"><input v-model="rule.speak" type="checkbox" /> Say it on the voice assistant's speaker</label><label class="field"><span>Keep recordings for (days)</span><input v-model.number="rule.keep_days" type="number" min="1" max="365" required /></label><button class="btn primary">Save</button></form></Modal>
    <Modal v-if="live" :title="live.name" wide @close="live = null"><img v-if="live.usb" :src="`/api/cameras/${enc(live.name)}/live.mjpeg`" :alt="live.name" /><video v-else :src="`/api/cameras/${enc(live.name)}/live.mp4`" autoplay muted playsinline controls /><p v-if="!live.usb" class="small dim">If nothing plays, the camera probably sends H.265. Set it to H.264, which every browser can show.</p></Modal>
  </div>
</template>
<style scoped>fieldset { border: 0; padding: 0; margin: 0; } a.shot { display: block; } .cam { display: grid; grid-template-columns: minmax(0, 12rem) minmax(0, 1fr) auto; gap: 0.8rem; margin-top: 1.1rem; } @media (max-width: 700px) { .cam { grid-template-columns: minmax(0, 1fr); } } figure { margin: 0; display: grid; gap: 0.5rem; } .shot { padding: 0; border: 1px solid var(--border); border-radius: 9px; overflow: hidden; background: var(--muted); aspect-ratio: 16/9; cursor: pointer; } img, video { width: 100%; height: 100%; object-fit: contain; display: block; } video { max-height: 70vh; }</style>
