<script setup>
import { computed, nextTick, reactive, ref, watch } from "vue";
import { npu, useLoad, busy } from "../lib/store.js";
import { act, api, del, post, put } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { bytes, enc } from "../lib/format.js";
import Agent from "../ui/Agent.vue";
import Places from "../ui/Places.vue";
import { useRoute, useRouter } from "vue-router";
const route = useRoute(), router = useRouter(), tabs = ["Chat", "Agent", "Where it runs", "Models", "Object detection", "Providers", "Connect"];
const { data, load } = useLoad("ai", 15);
const tab = computed({ get: () => (tabs.includes(route.query.tab) ? route.query.tab : tabs[0]), set: (t) => router.replace({ query: { tab: t } }) });
const who = ref(""), talk = ref([]), text = ref(""), stop = ref(null), end = ref(), withTools = ref(false), name = Math.random().toString(36).slice(2), speed = ref("");
async function send() {
  if (!text.value.trim() || stop.value) return;
  talk.value.push({ role: "user", content: text.value }); text.value = "";
  const messages = talk.value.map(({ role, content }) => ({ role, content }));
  talk.value.push({ role: "assistant", content: "", steps: [] });
  const a = talk.value.at(-1), c = (stop.value = new AbortController()), t = performance.now();
  let n = 0, first = 0;
  try {
    const r = await api("POST", "ai/chat", { provider: who.value, messages, tools: withTools.value, talk: name }, { signal: c.signal, text: false });
    const rd = r.body.pipeThrough(new TextDecoderStream()).getReader();
    let rest = "";
    for (;;) {
      const { value, done } = await rd.read();
      if (done) break;
      const lines = (rest + value).split("\n"); rest = lines.pop();
      for (const l of lines) {
        if (!l.startsWith("data: ") || l.includes("[DONE]")) continue;
        const v = JSON.parse(l.slice(6)), d = v.choices?.[0]?.delta?.content;
        if (v.tool) a.steps.push(v.tool);
        if (v.error) a.content += `\n[${v.error.message}]`;
        if (d) { first ||= performance.now(); n++; a.content += d; }
      }
      end.value?.scrollIntoView({ block: "nearest" });
    }
    if (n > 1) speed.value = `First word after ${((first - t) / 1000).toFixed(1)} s, then ${(n / ((performance.now() - first) / 1000)).toFixed(1)} tokens per second`;
  } catch (e) { if (e.name !== "AbortError") a.content += `\n[${e.message}]`; } finally { stop.value = null; }
}
const url = ref("");
const fetchModel = (u) => act(() => post("ai/models", { url: u })).then(load);
async function use(m) { await act(() => post("apps/llama/settings", { settings: { model: m.file } }), "Model changed"); load(); }
async function drop(m) { if (await ask({ title: `Delete ${m.file}?`, text: "You can download it again later.", ok: "Delete" })) { await act(() => del("ai/models/" + enc(m.file))); load(); } }
const prov = ref(null);
watch(data, (d) => { if (d && !prov.value) prov.value = d.providers.map((p) => ({ ...p, key: "" })); });
const saveProv = () => act(() => put("ai/providers", prov.value.map(({ name, url, model, key, api }) => ({ name, url, model, key, api }))), "Saved").then(() => { prov.value = null; load(); });
const offers = reactive({});
async function look4(p, i) { const m = await act(() => post("ai/providers/models", { name: p.name, url: p.url, key: p.key, api: p.api, model: "" })); if (m) offers[i] = m; }
const kinds = { openai: "OpenAI", anthropic: "Anthropic" }, usual = { openai: "https://api.openai.com/v1", anthropic: "https://api.anthropic.com/v1" };
const pic = reactive({ src: "", found: null, busy: false }), cv = ref();
async function look(f) {
  if (!f) return;
  Object.assign(pic, { src: URL.createObjectURL(f), found: null, busy: true });
  pic.found = await act(() => post("ai/vision", f)) || null; pic.busy = false;
  await nextTick();
  const img = new Image(); img.src = pic.src; await img.decode();
  const c = cv.value, x = c.getContext("2d"), s = Math.min(1, 1100 / img.width);
  c.width = img.width * s; c.height = img.height * s; x.drawImage(img, 0, 0, c.width, c.height);
  const css = getComputedStyle(document.documentElement);
  x.lineWidth = 2; x.font = "600 14px JetBrains Mono Variable, monospace"; x.strokeStyle = x.fillStyle = css.getPropertyValue("--signal");
  for (const o of (pic.found?.objects || []).filter((o) => !o.whole)) { const [l, t, r, b] = o.box.map((v) => v * s); x.strokeStyle = css.getPropertyValue("--signal"); x.strokeRect(l, t, r - l, b - t); const w = x.measureText(`${o.label} ${Math.round(o.score * 100)}%`).width + 8; x.fillStyle = css.getPropertyValue("--signal-solid"); x.fillRect(l, Math.max(0, t - 20), w, 20); x.fillStyle = "#fff"; x.fillText(`${o.label} ${Math.round(o.score * 100)}%`, l + 4, Math.max(14, t - 5)); }
}
const inUse = computed(() => data.value?.local.installed && (data.value.local.model || data.value.local.suggested[0].file));
const base = location.origin;
const ready = computed(() => who.value || data.value?.local.ready);
</script>
<template>
  <div class="page"><h1>AI</h1>
    <div class="tabs" role="tablist"><button v-for="t in tabs" :key="t" role="tab" :aria-selected="t === tab" :class="{ on: t === tab }" @click="tab = t">{{ t }}</button></div>
    <Panel v-if="tab === 'Chat'"><div class="row" style="margin-bottom: 1rem"><label class="row grow"><span class="dim small">Answered by</span><select v-model="who" style="width: auto; flex: 1 1 10rem; min-width: 0; max-width: 24rem"><option value="">This server{{ inUse ? `: ${inUse}` : "" }}</option><option v-for="n in data?.servers" :key="n" :value="`server:${n}`" translate="no">{{ n }}</option><option v-for="p in data?.providers" :key="p.name" :value="p.name" translate="no">{{ p.name }}</option></select></label><label class="check"><input v-model="withTools" type="checkbox" /> With tools</label><button v-if="talk.length" class="btn" @click="talk = []; speed = ''; act(() => del('agent/talks/' + name))">New chat</button></div>
      <p v-if="data && !ready" class="note">{{ !data.local.models.length ? "Download a model first, on the Models tab." : !data.local.installed ? "The model is ready. The app that runs it is not installed yet:" : "The local model is not running." }} <RouterLink v-if="data.local.models.length" to="/apps/llama">Local AI</RouterLink></p>
      <div class="talk" aria-live="polite"><div v-for="(m, i) in talk" :key="i" :class="m.role"><span class="hud">{{ m.role === "user" ? "You" : "Answer" }}</span><details v-for="(s, k) in m.steps" :key="k" class="small dim"><summary><code>{{ s.tool }}</code></summary><pre>{{ s.args }}</pre><pre>{{ s.result }}</pre></details><pre>{{ m.content || "…" }}</pre></div><span ref="end" /></div><p v-if="speed" class="small dim num">{{ speed }}</p>
      <form class="row top" @submit.prevent="send"><textarea v-model="text" class="grow" rows="2" aria-label="Message" placeholder="Ask something. Nothing leaves this server unless you choose another provider." @keydown.enter.exact.prevent="send" /><button v-if="stop" type="button" class="btn" @click="stop.abort()">Stop</button><button v-else class="btn primary" :disabled="!ready">Send</button></form></Panel>
    <Agent v-if="tab === 'Agent'" :providers="data?.providers" :servers="data?.servers" />
    <Places v-if="tab === 'Where it runs'" />
    <template v-if="tab === 'Models'"><Panel title="On this server" :note="!npu ? 'Language models run on the processor, or on a graphics card if its driver is installed: choose on the Performance page.' : `Language models run on the four processor cores, or as an experiment on the GPU: choose on the Performance page. Rockchip's software for them does not support this board's NPU. Expect a few words per second from small models.`">
        <Meter v-if="busy('ai-model')" label="Downloading" :value="(busy('ai-model')).percent ?? undefined" :warn="101" :text="(busy('ai-model')).message" />
        <p v-if="data && !data.local.models.length" class="empty">No models yet.</p><ul class="list"><li v-for="m in data?.local.models" :key="m.file"><span class="grow mono break">{{ m.file }}</span><span class="small dim num">{{ bytes(m.size) }}</span><span v-if="inUse === m.file" class="pill good">in use</span><button v-else-if="data.local.installed" class="btn" @click="use(m)">Use</button><button class="btn danger" @click="drop(m)">Delete</button></li></ul></Panel>
      <Panel title="Download"><ul class="list"><li v-for="s in data?.local.suggested" :key="s.file"><div class="grow" style="min-width: 60%"><strong>{{ s.name }}</strong><p class="small dim">{{ s.note }} {{ s.mb }} MB.</p></div><button class="btn" :disabled="data.local.models.some((m) => m.file === s.file)" @click="fetchModel(s.url)">Download</button></li></ul>
        <form class="row" style="margin-top: 1rem" @submit.prevent="fetchModel(url); url = ''"><input v-model="url" class="grow mono" type="url" pattern="https://.*\.gguf" required placeholder="https://…/model.gguf" aria-label="Address of a GGUF file" /><button class="btn">Download</button></form></Panel></template>
    <Panel v-if="tab === 'Object detection'" title="Find objects in a picture" note="YOLOv8 nano: people, animals, vehicles and other everyday things."><p v-if="data?.vision" class="note">Pictures go to <b translate="no">{{ data.vision.to }}</b>. <RouterLink to="/ai?tab=Where+it+runs">Where it runs</RouterLink></p><p v-else-if="data && !data.npu.ready" class="note">{{ data.npu.installed ? "Object detection is not running." : "Install Object detection first." }} <RouterLink to="/apps/npu-vision">Object detection</RouterLink></p><input type="file" accept="image/jpeg,image/png" aria-label="Picture" :disabled="!data?.npu.ready && !data?.vision" @change="look($event.target.files[0])" /><p v-if="pic.busy" class="empty">Looking…</p><canvas v-show="pic.src" ref="cv" role="img" aria-label="Picture with the objects marked" /><p v-if="pic.found" class="dim">{{ pic.found.objects?.length ? pic.found.objects.map((o) => o.label).join(", ") : "Nothing recognised." }} <span class="num">{{ pic.found.ms ? `${pic.found.ms} ms on the ${pic.found.engine}` : "" }}</span></p></Panel>
    <Panel v-if="tab === 'Providers' && prov" title="Other providers" note="Any service that speaks the OpenAI or the Anthropic protocol, also a server of your own. Messages you send to it leave this server."><form class="stack" @submit.prevent="saveProv"><fieldset v-for="(p, i) in prov" :key="i" class="grid" style="--min: 12rem"><label class="field"><span>Name</span><input v-model="p.name" required /></label><label class="field"><span>Protocol</span><select v-model="p.api" @change="p.url ||= usual[p.api]"><option v-for="(n, k) in kinds" :key="k" :value="k" translate="no">{{ n }}</option></select></label><label class="field"><span>Address ending in /v1</span><input v-model="p.url" class="mono" type="url" required /></label><label class="field"><span>Model</span><input v-model="p.model" class="mono" required :list="`models-${i}`" /><datalist :id="`models-${i}`"><option v-for="m in offers[i]" :key="m" :value="m" /></datalist></label><label class="field"><span>Key</span><input v-model="p.key" type="password" autocomplete="off" :placeholder="p.key_set ? 'saved; type to replace' : ''" /></label><div class="row"><button type="button" class="btn" @click="look4(p, i)">{{ offers[i] ? `${offers[i].length} models found` : "Find models" }}</button><button type="button" class="btn danger" @click="prov.splice(i, 1)">Remove</button></div></fieldset><div class="row"><button type="button" class="btn" @click="prov.push({ name: '', url: usual.openai, model: '', key: '', api: 'openai' })">Add a provider</button><button class="btn primary end">Save</button></div></form></Panel>
    <Panel v-if="tab === 'Connect'" title="Use it from other programs" note="Make a token on the page Your account first."><dl class="facts"><dt>OpenAI-compatible API, token type “ai”</dt><dd><code>{{ base }}/v1</code></dd><dt>MCP server for assistants, token type “mcp”</dt><dd><code>{{ base }}/mcp</code></dd></dl><RouterLink class="btn" style="margin-top: 1rem" to="/security">Make a token</RouterLink></Panel>
  </div>
</template>
<style scoped>.talk { display: grid; gap: 1rem; margin-bottom: 1rem; max-height: 60vh; overflow-y: auto; } .talk pre { font: inherit; margin-top: 0.2rem; } .talk .user { border-inline-start: 2px solid var(--signal); padding-inline-start: 0.9rem; } fieldset { border: 0; border-top: 1px solid var(--border); padding: 1rem 0 0; margin: 0; align-items: end; } canvas { max-width: 100%; margin: 1rem 0; border-radius: 9px; }</style>
