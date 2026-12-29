<script setup>
// One quantity against its limit. The state is also written, never shown by colour alone.
import { computed } from "vue";
import { useGlide } from "../lib/motion.js";
const p = defineProps({ label: String, value: Number, max: { type: Number, default: 100 }, text: String, warn: { type: Number, default: 85 }, sub: String });
const share = computed(() => (p.value == null || !p.max ? null : Math.min(100, (p.value / p.max) * 100)));
const said = useGlide(() => p.text || "");
</script>
<template>
  <div class="meter" role="group" :aria-label="`${label}: ${text}`">
    <div class="row"><span class="dim small grow">{{ label }}</span><strong class="num mono">{{ said }}</strong></div>
    <div class="track" :class="{ hot: share >= warn, off: share == null }"><i :style="{ transform: `scaleX(${(share ?? 0) / 100})` }" /></div>
    <span v-if="sub || share >= warn" class="small dim">{{ sub }}<template v-if="share >= warn"> {{ sub ? "·" : "" }} high</template></span>
  </div>
</template>
<style scoped>
.meter { display: grid; gap: 0.35rem; }
.track { height: 6px; border-radius: 3px; background: var(--muted); overflow: hidden; }
.track i { display: block; height: 100%; border-radius: 3px; background: var(--foreground); transform-origin: left; transition: transform 0.6s cubic-bezier(0.2, 0.8, 0.2, 1), background 0.3s; }
.track.hot i { background: var(--warning); } .track.off { background: repeating-linear-gradient(90deg, var(--muted) 0 6px, transparent 6px 10px); }
</style>
