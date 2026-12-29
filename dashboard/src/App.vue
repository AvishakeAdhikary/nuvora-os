<script setup>
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { Menu, Search, X, LogOut, Loader } from "@lucide/vue";
import { get, post, act } from "./lib/api.js";
import { state, can, connect, disconnect, refresh } from "./lib/store.js";
import { visible, allowed } from "./router.js";
import { loadUi } from "./lib/ui.js";
import { bootDone, bootSay } from "./lib/boot.js";
import Secure from "./pages/Secure.vue";
import SignIn from "./pages/SignIn.vue";
import Ask from "./ui/Ask.vue";
import Sure from "./ui/Sure.vue";
const route = useRoute(), router = useRouter();
const menu = ref(false), palette = ref(), q = ref(""), pick = ref(0), jobsOpen = ref(false);

async function start() {
  try { state.me = await get("me"); bootDone(); } catch (e) { if (state.plain) return bootDone(); bootSay(e.message); setTimeout(start, 3000); }
}
onMounted(start);
setTimeout(() => state.me || bootSay("Connecting…"), 2500);
watch(() => state.me?.user && !state.me.must_change && !state.me.must_second, (u) => { if (u) { connect(); refresh(); loadUi(); } else disconnect(); });
const nav = computed(visible);
const looking = computed(() => route.meta.area && route.meta.area !== "owner" && !route.meta.level && !["/files", "/share", "/ai"].includes(route.path) && !can(route.meta.area, 2));
watch(route, () => { menu.value = false; nextTick(() => document.querySelector("h1")?.focus?.()); });

const hits = computed(() => {
  const s = q.value.toLowerCase().trim();
  return nav.value.filter((p) => p.path && (!s || `${p.name} ${p.words}`.toLowerCase().includes(s))).slice(0, 9);
});
watch(q, () => (pick.value = 0));
function open() { q.value = ""; pick.value = 0; palette.value.showModal(); }
function go(p) { palette.value.close(); if (p) router.push(p.path); }
function keys(e) {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k" && state.me?.user && palette.value) { e.preventDefault(); palette.value.open ? palette.value.close() : open(); }
}
function move(e) {
  const d = { ArrowDown: 1, ArrowUp: -1 }[e.key];
  if (d) { e.preventDefault(); pick.value = (pick.value + d + hits.value.length) % (hits.value.length || 1); }
}
addEventListener("keydown", keys);
onUnmounted(() => removeEventListener("keydown", keys));
const running = computed(() => state.jobs.filter((j) => j.state === "running"));
async function leave() { await act(() => post("logout")); state.me = { ...state.me, user: null }; }
</script>
<template>
  <RouterView v-if="route.meta.open" />
  <Secure v-else-if="state.plain" />
  <span v-else-if="!state.me" hidden />
  <SignIn v-else-if="!state.me.user || state.me.must_change || state.me.must_second" @done="start" />
  <template v-else>
    <a class="skip" href="#main">Skip to content</a>
    <header class="bar">
      <button class="btn ghost icon menu" :aria-expanded="menu" aria-label="Menu" @click="menu = !menu"><X v-if="menu" /><Menu v-else /></button>
      <RouterLink to="/" class="logo"><Mark />{{ state.me.hostname || "nuvora" }}<i aria-hidden="true" /></RouterLink>
      <span v-if="!state.online" class="pill warn" role="status">Reconnecting</span>
      <button v-if="running.length" class="btn ghost end" :aria-expanded="jobsOpen" @click="jobsOpen = !jobsOpen"><Loader class="spin" /><span class="hide-s">{{ running.length === 1 ? running[0].title : `${running.length} jobs` }}</span></button>
      <button class="btn ghost" :class="{ end: !running.length }" aria-label="Find a page" @click="open"><Search /><kbd class="hide-s dim">Ctrl K</kbd></button>
      <button class="btn ghost icon" aria-label="Sign out" title="Sign out" @click="leave"><LogOut /></button>
    </header>
    <section v-if="jobsOpen && running.length" class="jobs panel" aria-label="Running jobs">
      <Meter v-for="j in running" :key="j.id" :label="j.title" :value="j.percent ?? undefined" :warn="101" :text="j.percent == null ? 'working' : j.percent + '%'" :sub="j.message" />
    </section>
    <div class="shell">
      <nav :class="{ open: menu }" aria-label="Pages">
        <template v-for="p in nav" :key="p.path || p.group">
          <span v-if="p.group" class="hud">{{ p.group }}</span>
          <RouterLink v-else :to="p.path" :title="p.name" :class="{ on: p.path === '/' ? route.path === '/' : route.path.startsWith(p.path) }"><component :is="p.icon" aria-hidden="true" />{{ p.name }}</RouterLink>
        </template>
      </nav>
      <main id="main" tabindex="-1">
        <p v-if="!allowed(route.meta)" class="empty">Your account cannot open this page. An owner can change that on the Users page.</p>
        <RouterView v-else v-slot="{ Component }"><p v-if="looking" class="note" style="margin-bottom: 1rem">Your account can look here, but not change anything.</p><Suspense><component :is="Component" :key="route.path" /></Suspense></RouterView>
      </main>
    </div>
    <dialog ref="palette" class="palette" aria-label="Find a page" @click.self="palette.close()">
      <input v-model="q" type="text" placeholder="Go to a page" aria-label="Go to a page" autofocus @keydown="move" @keydown.enter.prevent="go(hits[pick])" />
      <ul class="list"><li v-for="(p, i) in hits" :key="p.path"><button :class="{ on: i === pick }" @click="go(p)" @pointermove="pick = i"><component :is="p.icon" />{{ p.name }}</button></li></ul>
      <p v-if="!hits.length" class="empty">No page matches.</p>
    </dialog>
  </template>
  <Ask />
  <Sure />
  <TransitionGroup name="toast" tag="div" class="toasts" role="status" aria-live="polite"><div v-for="t in state.toasts" :key="t.id" class="panel" :class="t.kind"><span class="pill" :class="t.kind">{{ t.kind === "bad" ? "Problem" : "Done" }}</span> <span class="break clamp">{{ t.text }}</span></div></TransitionGroup>
</template>
<style scoped>
.skip { position: fixed; inset-inline-start: 1rem; top: -4rem; z-index: 50; background: var(--popover); padding: 0.7rem 1rem; border-radius: 9px; } .skip:focus { top: 0.6rem; }
.bar { position: fixed; inset: 0 0 auto; z-index: 20; height: 3.5rem; display: flex; align-items: center; gap: 0.35rem; padding: 0 0.9rem; background: color-mix(in oklch, var(--background), transparent 18%); backdrop-filter: blur(12px); border-bottom: 1px solid var(--border); }
.logo svg { height: 1.5rem; vertical-align: -0.42rem; margin-inline-end: 0.5rem; } .logo { font: 600 0.98rem/1 var(--mono); text-decoration: none; padding: 0.8rem 0.4rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; } .logo b { color: var(--signal); }
.logo i { display: inline-block; width: 0.5em; height: 1.05em; margin-inline-start: 0.2em; vertical-align: -0.17em; background: var(--signal); animation: caret 1.06s steps(1) infinite; } @keyframes caret { 50% { opacity: 0; } }
.spin { animation: spin 1.4s linear infinite; } @keyframes spin { to { transform: rotate(1turn); } }
.jobs { position: fixed; inset-inline-end: 0.9rem; top: 4rem; z-index: 20; width: min(24rem, calc(100vw - 1.8rem)); display: grid; gap: 1rem; background: var(--popover); }
.shell { display: grid; grid-template-columns: 14.5rem minmax(0, 1fr); padding-top: 3.5rem; }
nav { position: sticky; top: 3.5rem; height: calc(100dvh - 3.5rem); overflow-y: auto; padding: 1rem 0.7rem 2rem; border-inline-end: 1px solid var(--border); scrollbar-width: thin; }
nav .hud { display: block; padding: 1.1rem 0.75rem 0.4rem; }
nav a { display: flex; align-items: center; gap: 0.7rem; min-height: 2.35rem; padding: 0 0.75rem; border-radius: 9px; font: 450 0.86rem/1.2 var(--mono); color: var(--muted-foreground); text-decoration: none; }
nav a { transition: color 0.15s, background 0.15s, box-shadow 0.2s; } nav a:hover { color: var(--foreground); background: var(--muted); } nav a.on { color: var(--foreground); background: var(--muted); box-shadow: inset 2px 0 var(--signal); } nav svg, .palette svg { width: 1.05rem; height: 1.05rem; flex: none; }
main { padding: 1.6rem clamp(0.9rem, 3vw, 2.2rem) 5rem; min-width: 0; max-width: 88rem; outline: 0; }
.menu { display: none; }
.palette { padding: 0.8rem; margin-top: 12vh; } .palette ul { margin-top: 0.6rem; } .palette li { border: 0; padding: 0; } .palette button { display: flex; align-items: center; gap: 0.7rem; width: 100%; min-height: 2.6rem; padding: 0 0.8rem; font: 450 0.9rem var(--mono); color: var(--muted-foreground); background: none; border: 0; border-radius: 9px; cursor: pointer; } .palette button.on { background: var(--muted); color: var(--foreground); }
.clamp { display: -webkit-box; -webkit-line-clamp: 4; -webkit-box-orient: vertical; overflow: hidden; } .toasts { position: fixed; z-index: 60; inset-inline-end: 0.9rem; bottom: 0.9rem; display: grid; gap: 0.5rem; width: min(26rem, calc(100vw - 1.8rem)); pointer-events: none; } .toasts .panel { background: var(--popover); padding: 0.8rem; font-size: 0.88rem; display: flex; gap: 0.7rem; align-items: center; }
.toast-enter-active, .toast-leave-active, .toast-move { transition: transform 0.25s cubic-bezier(0.2, 0.8, 0.2, 1), opacity 0.25s; } .toast-enter-from, .toast-leave-to { opacity: 0; transform: translateY(0.8rem); } .toast-leave-active { position: absolute; inset-inline: 0; bottom: 0; }
@media (max-width: 960px) {
  .shell { grid-template-columns: minmax(0, 1fr); } .menu { display: inline-flex; }
  nav { display: none; position: fixed; inset: 3.5rem 0 0; z-index: 15; height: auto; background: var(--background); border: 0; } nav.open { display: block; animation: rise 0.2s ease-out; } nav a { min-height: 2.8rem; }
}
</style>
