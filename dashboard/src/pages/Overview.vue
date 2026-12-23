<script setup>
import { computed } from "vue";
import { state, admin, useLoad } from "../lib/store.js";
import { bytes, rate, pct, deg, span } from "../lib/format.js";
const o = computed(() => ({ ...state.over, ...state.live }));
const { data: apps } = useLoad("apps", 15);
const mem = computed(() => o.value.memory);
const hot = computed(() => (o.value.temperatures || []).reduce((m, t) => (t.celsius > (m?.celsius ?? -1) ? t : m), null));
const here = computed(() => (apps.value || []).filter((a) => a.installed));
const link = (a) => `${location.protocol}//${location.hostname}:${a.port}${a.path || ""}`;
const word = { running: "good", stopped: "", starting: "warn", failed: "bad" };
</script>
<template>
  <div class="page">
    <div class="row"><h1>Overview</h1><span class="dim small end">Up {{ span(o.uptime) }}</span></div>
    <Panel v-if="state.alerts.length" title="Needs attention"><ul class="list"><li v-for="a in state.alerts" :key="a.title"><span class="pill" :class="a.level">{{ { bad: 'problem', warn: 'warning' }[a.level] ?? 'note' }}</span><span class="grow break">{{ a.title }}</span><RouterLink v-if="a.page && admin" class="btn" :to="'/' + a.page">Open</RouterLink></li></ul></Panel>
    <Panel v-if="o.point">
      <div class="grid" style="--min: 13rem">
        <Meter label="Processor" :value="o.point.cpu" :text="pct(o.point.cpu)" :sub="o.cpu?.mhz?.[0] ? `${Math.round(Math.max(...o.cpu.mhz))} MHz` : ''" />
        <Meter label="Memory" :value="mem?.total - mem?.available" :max="mem?.total" :text="bytes(mem?.total - mem?.available)" :sub="`of ${bytes(mem?.total)}`" />
        <Meter label="Data space" :value="o.space?.data ? o.space.data.total - o.space.data.available : undefined" :max="o.space?.data?.total" :text="o.space?.data ? bytes(o.space.data.total - o.space.data.available) : 'not available'" :sub="o.space?.data ? `${bytes(o.space.data.available)} free` : ''" />
        <Meter label="Hottest sensor" :value="hot?.celsius" :max="100" :warn="80" :text="deg(hot?.celsius)" :sub="hot?.name || 'No sensor on this machine'" />
      </div>
    </Panel>
    <Panel title="Now"><div class="grid" style="--min: 17rem">
      <Line title="Processor" :points="state.points" field="cpu" :format="pct" :max="100" />
      <Line title="Memory" :points="state.points" field="memory" :format="pct" :max="100" />
      <Line title="Network in" :points="state.points" field="rx" :format="rate" />
      <Line title="Network out" :points="state.points" field="tx" :format="rate" />
    </div></Panel>
    <Panel title="Applications"><template #actions><RouterLink class="btn" to="/apps">{{ here.length ? "All applications" : "Browse the catalogue" }}</RouterLink></template>
      <p v-if="!apps" class="empty">Loading…</p><p v-else-if="!here.length" class="empty">Nothing is installed yet.</p>
      <ul v-else class="list"><li v-for="a in here" :key="a.id"><RouterLink :to="'/apps/' + a.id" class="grow">{{ a.name }}</RouterLink><span class="small dim num">{{ a.memory ? bytes(a.memory) : "" }}</span><span class="pill" :class="word[a.state]">{{ a.state }}</span>
        <a v-if="a.port && !a.local && a.state === 'running'" class="btn" :href="link(a)" target="_blank" rel="noopener">Open</a></li></ul></Panel>
    <Panel title="This server"><dl class="facts"><dt>Board</dt><dd>{{ o.board || "Not a known board" }}</dd><dt>NuvoraOS</dt><dd>{{ o.version }}</dd><dt>Kernel</dt><dd>{{ o.kernel }}</dd><dt>System slot</dt><dd>{{ o.slot || "not started from a slot" }}</dd></dl></Panel>
  </div>
</template>
