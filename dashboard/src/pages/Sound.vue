<script setup>
import { computed, reactive, ref } from "vue";
import { useLoad, busy } from "../lib/store.js";
import { act, post } from "../lib/api.js";
import { ask } from "../lib/ask.js";
const { data, error, load } = useLoad("audio", 6);
const send = async (b, done) => { const r = await act(() => post("audio", b), done); load(); return r; };
const working = computed(() => busy("sound"));
const paired = computed(() => data.value?.speakers.filter((s) => s.paired) || []);
const found = computed(() => data.value?.speakers.filter((s) => !s.paired) || []);
const single = computed(() => data.value?.outputs.filter((o) => !o.members) || []);
const name = (id) => data.value?.outputs.find((o) => o.name === id)?.label || paired.value.find((s) => id.includes(s.mac.replaceAll(":", "_")))?.name || id;
const signal = (n) => (n == null ? "" : n > -60 ? "strong signal" : n > -75 ? "fair signal" : "weak signal");
const g = reactive({ open: false, name: "", members: [] }), more = ref("");
function edit(o) { Object.assign(g, { open: true, name: o?.label || "", members: [...(o?.members || [])] }); }
// Speakers of the group that are switched off right now stay selectable.
const choices = computed(() => [...new Set([...single.value.map((o) => o.name), ...g.members])]);
async function save() { if (await send({ do: "group", name: g.name, members: g.members }, "Group saved")) g.open = false; }
async function ungroup(o) { if (await ask({ title: `Remove the group ${o.label}?`, text: "The speakers themselves stay connected.", ok: "Remove" })) send({ do: "ungroup", name: o.name }, "Group removed"); }
async function forget(s) { if (await ask({ title: `Forget ${s.name}?`, text: "To use it again you have to pair it again.", ok: "Forget" })) send({ do: "forget", mac: s.mac }, "Speaker forgotten"); }
</script>
<template>
  <div class="page"><div class="row"><h1 class="grow">Sound</h1><button v-if="data?.on" class="btn" :disabled="!!working || !!data.users.length" :title="data.users.length ? 'An app uses sound' : ''" @click="send({ do: 'power', on: false })">Turn off</button></div>
    <p v-if="error" class="note">{{ error }}</p>
    <p v-if="working" class="note" role="status">{{ working.message || working.title }}</p>
    <Panel v-if="data && !data.on" title="Sound is off" note="Turn it on to use USB speakers, microphones and Bluetooth speakers. It takes no memory while it is off."><button class="btn primary" :disabled="!!working" @click="send({ do: 'power', on: true })">Turn on</button></Panel>
    <template v-if="data?.on">
      <Panel title="Outputs" note="Apps play on the output marked as default. A group plays on all its speakers in step.">
        <template #actions><button class="btn" :disabled="single.length < 2" @click="edit()">New group</button></template>
        <p v-if="!data.outputs.length" class="empty">No speakers yet. Plug in a USB speaker, or pair a Bluetooth speaker below.</p>
        <ul class="out"><li v-for="o in data.outputs" :key="o.name">
          <div class="row"><strong class="grow">{{ o.label }}</strong><span v-if="o.default" class="pill good">default</span><button v-else class="btn" @click="send({ do: 'default', name: o.name })">Use as default</button><button class="btn" @click="send({ do: 'test', name: o.name, seconds: o.members ? 20 : 4 })">Test</button><button v-if="o.members || o.delay_ms != null" class="btn" :aria-expanded="more === o.name" @click="more = more === o.name ? '' : o.name">More</button></div>
          <p v-if="o.members" class="small dim">Plays on {{ o.members.map(name).join(", ") }}</p>
          <label class="vol"><span class="small dim">Volume</span><input type="range" min="0" max="100" :value="o.volume" :aria-label="`Volume of ${o.label}`" @change="send({ do: 'volume', name: o.name, percent: +$event.target.value, muted: false })" /><span class="num">{{ o.muted ? "muted" : `${o.volume}%` }}</span></label>
          <div v-if="more === o.name" class="stack">
            <div v-if="o.members" class="row"><button class="btn" @click="edit(o)">Change speakers</button><button class="btn danger" @click="ungroup(o)">Remove group</button></div>
            <label v-else class="vol"><span class="small dim">Delay</span><input type="range" min="-500" max="500" step="5" :value="o.delay_ms" :aria-label="`Delay of ${o.label}`" @change="send({ do: 'delay', name: o.name, ms: +$event.target.value })" /><span class="num">{{ o.delay_ms }} ms</span></label>
            <p v-if="!o.members" class="small dim">Only needed when this speaker is early or late in a group. Play the test on the group and move this until the beats are one.</p>
          </div></li></ul></Panel>
      <Panel title="Microphones"><p v-if="!data.inputs.length" class="empty">No microphone. Plug in a USB microphone to talk to the voice assistant.</p>
        <ul class="out"><li v-for="o in data.inputs" :key="o.name"><div class="row"><strong class="grow">{{ o.label }}</strong><span v-if="o.default" class="pill good">default</span><button v-else class="btn" @click="send({ do: 'default', name: o.name })">Use as default</button></div>
          <label class="vol"><span class="small dim">Level</span><input type="range" min="0" max="100" :value="o.volume" :aria-label="`Level of ${o.label}`" @change="send({ do: 'volume', name: o.name, percent: +$event.target.value, muted: false })" /><span class="num">{{ o.volume }}%</span></label></li></ul></Panel>
      <Panel title="Bluetooth speakers" :note="data.adapters.length ? `${data.adapters.length === 1 ? 'One adapter' : data.adapters.length + ' adapters'}. One adapter carries two or three speakers well; add another for more.` : ''">
        <template #actions><button class="btn" :disabled="!!working || !data.adapters.length" @click="send({ do: 'scan' })">Look for speakers</button></template>
        <p v-if="!data.adapters.length" class="note">This board has no Bluetooth of its own. Plug in a USB Bluetooth adapter.</p>
        <ul class="out"><li v-for="s in paired" :key="s.mac + s.adapter" class="row"><span class="grow"><strong>{{ s.name }}</strong><span class="small dim"> {{ s.battery != null ? `battery ${s.battery}%` : "" }}</span></span><span class="pill" :class="{ good: s.connected }">{{ s.connected ? "connected" : "away" }}</span><button class="btn" :disabled="!!working" @click="send({ do: s.connected ? 'disconnect' : 'connect', mac: s.mac })">{{ s.connected ? "Disconnect" : "Connect" }}</button><button class="btn danger" @click="forget(s)">Forget</button></li>
          <li v-for="s in found" :key="s.mac + s.adapter" class="row"><span class="grow"><strong>{{ s.name }}</strong><span class="small dim"> {{ signal(s.signal) }}</span></span><button class="btn primary" :disabled="!!working" @click="send({ do: 'pair', mac: s.mac })">Pair</button></li></ul></Panel>
    </template>
    <Modal v-if="g.open" title="Speaker group" @close="g.open = false"><form class="stack" @submit.prevent="save"><label class="field"><span>Name</span><input v-model="g.name" required maxlength="40" placeholder="Whole house" /></label><fieldset class="stack"><legend class="small dim">Speakers</legend><label v-for="c in choices" :key="c" class="check"><input v-model="g.members" type="checkbox" :value="c" /><span>{{ name(c) }}</span></label></fieldset><button class="btn primary" :disabled="g.members.length < 2">Save</button></form></Modal>
  </div>
</template>
<style scoped>.out { list-style: none; margin: 0; padding: 0; } .out li { padding: 0.9rem 0; border-top: 1px solid var(--border); } .out li:first-child { border-top: 0; padding-top: 0; } .vol { display: grid; grid-template-columns: 4rem minmax(0, 1fr) 4.5rem; gap: 0.8rem; align-items: center; margin-top: 0.6rem; } .vol .num { text-align: right; } fieldset { border: 0; padding: 0; margin: 0; }</style>
