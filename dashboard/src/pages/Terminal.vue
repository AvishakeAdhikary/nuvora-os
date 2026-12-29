<script setup>
import { nextTick, onUnmounted, ref } from "vue";
import { useLoad, owner } from "../lib/store.js";
import { act, post } from "../lib/api.js";
const { data, load } = useLoad("terminal"), on = ref(false), el = ref();
let term, ws, ro;
async function toggle(enable) { if (await act(() => post("terminal", { enable }), enable ? "Terminal turned on" : "Terminal turned off")) load(); }
async function open() {
  const r = await act(() => post("terminal"));
  if (!r) return;
  const [{ Terminal }, { FitAddon }] = await Promise.all([import("@xterm/xterm"), import("@xterm/addon-fit"), import("@xterm/xterm/css/xterm.css")]);
  on.value = true; await nextTick();
  const fit = new FitAddon();
  term = new Terminal({ fontFamily: '"JetBrains Mono Variable", monospace', fontSize: 14, cursorBlink: true, theme: { background: "#0a0707", foreground: "#f1eeee", cursor: "#f0323c" } });
  term.loadAddon(fit); term.open(el.value); fit.fit(); term.focus();
  ws = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/api/terminal/socket?ticket=${r.ticket}&cols=${term.cols}&rows=${term.rows}`);
  ws.binaryType = "arraybuffer";
  ws.onmessage = (e) => term.write(new Uint8Array(e.data));
  ws.onclose = () => { term?.write("\r\n[closed]\r\n"); close(); };
  const enc = new TextEncoder();
  term.onData((d) => ws.readyState === 1 && ws.send(enc.encode(d)));
  term.onResize(({ cols, rows }) => ws.readyState === 1 && ws.send(`${cols},${rows}`));
  ro = new ResizeObserver(() => fit.fit()); ro.observe(el.value);
}
function close() { ro?.disconnect(); ws?.close(); term?.dispose(); term = ws = ro = null; on.value = false; }
onUnmounted(close);
</script>
<template>
  <div class="page"><div class="row"><h1 class="grow">Terminal</h1><button v-if="on" class="btn" @click="close">Close</button></div>
    <div v-if="on" ref="el" class="term" /><Panel v-else-if="data" :title="data.enabled ? 'Open a shell' : 'The terminal is off'" :note="data.enabled ? owner ? 'You sign in as the administrator. If your last check is older than 15 minutes, you are asked again who you are.' : 'You get your own account without administrator rights. It starts in your private files.' : owner ? 'Owners get full control of the server with it, everybody else with this permission only their own account. It stays off until you turn it on.' : 'An owner can turn it on.'"><div class="row"><button v-if="data.enabled" class="btn primary" @click="open">Open</button><button v-if="owner" class="btn" :class="{ primary: !data.enabled }" @click="toggle(!data.enabled)">{{ data.enabled ? "Turn off" : "Turn on" }}</button></div></Panel></div>
</template>
<style scoped>.term { height: calc(100dvh - 12rem); min-height: 18rem; background: #0a0707; border: 1px solid var(--border); border-radius: var(--radius); padding: 0.7rem; overflow: hidden; }</style>
