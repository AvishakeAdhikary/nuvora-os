<script setup>
import { computed } from "vue";
import { useLoad, busy, state } from "../lib/store.js";
import { act, post } from "../lib/api.js";
import { bytes } from "../lib/format.js";
const { data } = useLoad("apps", 15), { data: files } = useLoad("files"), { data: hw } = useLoad("hardware");
const ids = ["jellyfin", "seerr", "radarr", "sonarr", "prowlarr", "qbittorrent", "aria2", "ytptube", "holyarrs", "navidrome", "audiobookshelf", "romm", "fireshare", "immich", "opentubex-sync"];
const list = computed(() => ids.map((i) => data.value?.find((a) => a.id === i)).filter(Boolean));
const lib = computed(() => files.value?.roots?.[0]?.space);
const link = (a) => `http://${location.hostname}:${a.port}${a.path || ""}`;
const linkable = computed(() => list.value.filter((a) => ["radarr", "sonarr", "prowlarr", "qbittorrent", "seerr"].includes(a.id) && a.state === "running").length);
const last = computed(() => state.jobs.find((j) => j.subject === "media"));
const video = computed(() => hw.value?.tests?.video);
const word = { running: "good", starting: "warn", failed: "bad" };
</script>
<template>
  <div class="page"><h1>Media</h1>
    <Panel title="Library" note="All media apps use the same folders: Movies, Shows, Music, Audiobooks, Podcasts, Photos, Clips, Roms and Downloads."><template #actions><RouterLink class="btn" to="/files?path=library">Open the files</RouterLink></template><Meter v-if="lib" label="Used on the data partition" :value="lib.total - lib.available" :max="lib.total" :text="`${bytes(lib.available)} free`" /></Panel>
    <Panel title="Media apps"><ul class="list"><li v-for="a in list" :key="a.id"><div class="grow" style="min-width: 60%"><RouterLink :to="'/apps/' + a.id">{{ a.name }}</RouterLink><p class="small dim">{{ a.summary }}</p></div><span class="pill" :class="word[a.state]">{{ a.installed ? a.state : "not installed" }}</span><a v-if="a.state === 'running' && !a.local" class="btn" :href="link(a)" target="_blank" rel="noopener">Open</a></li></ul></Panel>
    <Panel title="Connect the media apps" note="Tells Prowlarr, Radarr, Sonarr and qBittorrent about each other, sets the library folders, and adds Radarr and Sonarr to Jellyseerr once you have signed in there. Safe to run again."><button class="btn primary" :disabled="linkable < 2 || !!busy('media')" @click="act(() => post('apps/media-link'))">Connect them</button><p v-if="linkable < 2" class="small dim" style="margin-top: 0.6rem">Install at least two of these apps first.</p><pre v-if="last" class="out" style="margin-top: 0.8rem">{{ last.result?.length ? last.result.join("\n") : last.message }}</pre></Panel>
    <Panel title="Hardware video"><p class="dim">{{ !video ? "Not tested on this system yet." : video.ok ? "The last hardware test decoded and encoded video on the board's video engine." : "The last hardware test failed: " + video.error }}</p><RouterLink class="btn" style="margin-top: 0.8rem" to="/health?tab=Tests">Hardware tests</RouterLink></Panel>
  </div>
</template>
