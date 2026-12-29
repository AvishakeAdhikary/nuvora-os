<script setup>
import { computed, reactive, ref, watch } from "vue";
import { useLoad, busy, state } from "../lib/store.js";
import { act, post, put } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { bytes, when } from "../lib/format.js";
const { data, load } = useLoad("backups"), { data: apps } = useLoad("apps"), { data: storage } = useLoad("storage");
const f = reactive({ enabled: false, at: "03:00", dest: "", keep: 3, skip: [] });
const auto = reactive({ enabled: false, at: "04:00" });
let filled = false;
watch(data, (d) => { if (!filled && d) { filled = true; Object.assign(f, d.schedule || {}); Object.assign(auto, d.autoupdate || {}); } });
const mine = computed(() => (apps.value || []).filter((a) => a.installed && a.has_data));
const flat = (d) => [d, ...(d.children || []).flatMap(flat)];
const { data: remote } = useLoad("storage/remote", 30);
const places = computed(() => [...(storage.value?.drives || []).flatMap(flat).flatMap((p) => p.mountpoints || []).filter((m) => m?.startsWith("/media/")), ...(remote.value || []).filter((r) => r.state?.on && !r.remote.read_only).map((r) => `/media/${r.remote.dir}`)]);
const far = (p) => (remote.value || []).some((r) => p === `/media/${r.remote.dir}`);
const name = (id) => apps.value?.find((a) => a.id === id)?.name || id;
const working = computed(() => state.jobs.some((j) => j.state === "running" && /Back up|Restore/.test(j.title)));
const now = (id) => act(() => post("backups", { id, dest: f.dest }));
async function restore(b) {
  const word = "restore";
  if ((await ask({ title: `Restore ${name(b.app)}?`, text: `The app's current data is replaced with the backup from ${when(b.time)}.`, word, ok: "Restore" })) === word) act(() => post("backups/restore", { id: b.app, dest: data.value.dest, file: b.file }));
}
const skip = (id, on) => (f.skip = on ? f.skip.filter((x) => x !== id) : [...f.skip, id]);
</script>
<template>
  <div class="page">
    <h1>Backups</h1>
    <p class="note">A backup holds an app's data, settings and passwords. The app pauses for the time it takes. Files in the media library are not included: copy those to a drive or another computer yourself.</p>
    <Panel title="Every day"><form class="stack" @submit.prevent="act(() => put('backups/schedule', { ...f }), 'Schedule saved').then(load)">
      <label class="check"><input v-model="f.enabled" type="checkbox" /> Back up all apps every day</label>
      <div class="grid" style="--min: 12rem"><label class="field"><span>Start time</span><input v-model="f.at" type="time" required /></label><label class="field"><span>Keep per app</span><input v-model.number="f.keep" type="number" min="1" max="60" required /></label>
        <label class="field"><span>Save to</span><select v-model="f.dest"><option value="">This server's own drive</option><option v-for="p in places" :key="p" :value="p">{{ p.slice(7) }}</option></select><small v-if="!f.dest">A backup on the same drive is lost when that drive fails. Use another drive if you can.</small><small v-else-if="far(f.dest)">Backups contain passwords, and everybody who can read this folder on the other computer can read them. Choose a folder only you can open.</small></label></div>
      <fieldset v-if="mine.length" class="row"><legend class="dim small">Include</legend><label v-for="a in mine" :key="a.id" class="check"><input type="checkbox" :checked="!f.skip.includes(a.id)" @change="skip(a.id, $event.target.checked)" /> {{ a.name }}</label></fieldset>
      <div class="row"><span class="dim small">Last run: {{ data?.last ? when(data.last.time) + (data.last.failed?.length ? ", with problems" : "") : "never" }}</span><button class="btn end" type="button" :disabled="working || !mine.length" @click="now('')">Back up everything now</button><button class="btn primary">Save</button></div></form></Panel>
    <Panel title="Saved backups"><p v-if="data?.error" class="note">{{ data.error }}</p><p v-if="data && !data.files?.length" class="empty">No backups yet.</p>
      <ul class="list"><li v-for="b in data?.files" :key="b.file"><strong>{{ name(b.app) }}</strong><span class="grow small dim num">{{ when(b.time) }} · {{ bytes(b.size) }}</span><button class="btn" :disabled="working || !!busy(b.app)" @click="restore(b)">Restore</button></li></ul></Panel>
    <Panel title="Automatic app updates" note="Only apps that you marked for automatic updates on their own page. A failed update goes back to the version before it."><form class="row" @submit.prevent="act(() => put('apps-autoupdate', { ...auto }), 'Saved')"><label class="check"><input v-model="auto.enabled" type="checkbox" /> Update every day at</label><input v-model="auto.at" type="time" required style="width: 8rem" /><button class="btn primary end">Save</button></form></Panel>
  </div>
</template>
<style scoped>fieldset { border: 0; padding: 0; margin: 0; } legend { padding: 0; }</style>
