<script setup>
// The small display on pins 3 and 5: settings, and a copy of what it shows right now.
import { computed, reactive, ref, watch } from "vue";
import { useLoad } from "../lib/store.js";
import { act, put } from "../lib/api.js";
const { data: d, load } = useLoad("panel", 3);
const pages = { address: "Name and address", load: "Load and temperature", storage: "Memory and storage", apps: "Apps and problems" };
const f = reactive({}), shown = reactive({}), night = ref(false), restart = ref(false), el = ref();
let filled = false;
watch(d, (v) => {
  if (!v) return;
  if (!filled) { filled = true; Object.assign(f, v.saved); for (const p in pages) shown[p] = !f.pages.length || f.pages.includes(p); night.value = f.night_from !== f.night_to; }
  if (v.running) restart.value = false;
});
// One byte holds eight points on top of each other, as the display itself stores them.
watch([d, el], () => {
  const c = el.value?.getContext("2d"), hex = d.value?.frame;
  if (!c) return;
  c.fillStyle = "#05070a"; c.fillRect(0, 0, 128, 64);
  for (let i = 0; i < 1024 && hex; i++) { const b = parseInt(hex.substr(i * 2, 2), 16); for (let k = 0; k < 8; k++) if (b >> k & 1) { const y = (i >> 7) * 8 + k; c.fillStyle = y < 16 ? "#ffd84a" : "#6fc3ff"; c.fillRect(i & 127, y, 1, 1); } }
}, { flush: "post" });
const list = computed(() => Object.keys(pages).filter((p) => shown[p]));
async function save(on) {
  const all = list.value.length === Object.keys(pages).length, body = { ...f, on, pages: all ? [] : list.value, night_from: night.value ? +f.night_from : 0, night_to: night.value ? +f.night_to : 0 };
  const r = await act(() => put("panel", body), on ? "Saved" : "The display is off");
  if (!r) return;
  f.on = on; restart.value = on && r.restart; await load();
}
</script>
<template>
  <Panel v-if="d" title="Small display" note="An OLED with 128 by 64 points (SSD1306 or SH1106) shows the address and the load without a monitor.">
    <template #actions><span class="pill" :class="d.running ? 'good' : f.on ? 'warn' : ''">{{ d.running ? "on" : f.on ? "waiting" : "off" }}</span></template>
    <div class="grid" style="--min: 17rem">
      <figure><canvas ref="el" width="128" height="64" role="img" aria-label="What the display shows" /><figcaption class="small dim">{{ d.running ? "This is what the display shows now." : "The picture appears here once the display works." }}</figcaption></figure>
      <div class="stack tight small"><strong>Four wires, with the power off</strong><dl class="facts" translate="no"><dt>VCC</dt><dd>pin 1 (3.3 V)</dd><dt>SDA</dt><dd>pin 3</dd><dt>SCL</dt><dd>pin 5</dd><dt>GND</dt><dd>pin 9</dd></dl><p class="dim">Check the order printed on your display, because it differs between makers.</p></div></div>
    <p v-if="restart" class="note" role="status">Saved. The display starts working after a restart, because its connection has to be switched on first.</p><p v-if="d.error" class="note">{{ d.error }}</p>
    <form class="stack" @submit.prevent="save(true)"><fieldset class="row"><legend class="dim small">Pages</legend><label v-for="(name, p) in pages" :key="p" class="check"><input v-model="shown[p]" type="checkbox" /> {{ name }}</label></fieldset>
      <div class="grid" style="--min: 15rem"><Limit v-model="f.brightness" label="Brightness" unit="%" :min="0" :max="100" note="Darker pictures burn in less." /><Limit v-model="f.seconds" label="Time for each page" unit="s" :min="2" :max="120" />
        <label class="field"><span>Chip</span><select v-model="f.chip"><option value="auto">Find out automatically</option><option value="ssd1306" translate="no">SSD1306</option><option value="sh1106" translate="no">SH1106</option></select><small>Choose SH1106 if the picture is shifted by two points.</small></label></div>
      <div class="row"><label class="check"><input v-model="f.flip" type="checkbox" /> Upside down</label><label class="check"><input v-model="night" type="checkbox" /> Dark at night</label><template v-if="night"><label class="row small">from <input v-model.number="f.night_from" class="hour" type="number" min="0" max="23" required aria-label="Dark from this hour" /></label><label class="row small">to <input v-model.number="f.night_to" class="hour" type="number" min="0" max="23" required aria-label="Dark until this hour" /></label></template></div>
      <div class="row"><button v-if="f.on" type="button" class="btn end" @click="save(false)">Switch off</button><button class="btn primary" :class="{ end: !f.on }" :disabled="!list.length">{{ f.on ? "Save" : "Switch on" }}</button></div></form></Panel>
</template>
<style scoped>figure { margin: 0; display: grid; gap: 0.4rem; } canvas { width: 100%; max-width: 24rem; image-rendering: pixelated; border: 1px solid var(--border-strong); border-radius: 9px; background: #05070a; } form { margin-top: 1rem; } fieldset { border: 0; margin: 0; padding: 0; } .hour { width: 4.6rem !important; min-height: 2.2rem !important; }</style>
